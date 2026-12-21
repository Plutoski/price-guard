//! # Price Guard
//!
//! One price, many oracles, no blind trust.
//!
//! The guard reads the same pair from several oracles (Reflector / any SEP-40,
//! RedStone feeds, Chainlink Data Feeds), throws away anything stale, missing or
//! out of line, and only answers when enough independent sources agree.
//!
//! * `get_price()`  -> the guarded median, or a typed refusal (`GuardError`).
//! * `report()`     -> per-source status + verdict, for dashboards and debugging.
#![no_std]

mod sources;
#[cfg(test)]
mod test;

pub use sources::{Asset, PriceData, Source};

use soroban_sdk::{
    contract, contracterror, contractevent, contractimpl, contracttype, panic_with_error, Address,
    Env, Vec,
};

/// Most sources a guard can hold. Keeps cost bounded and lets us sort on the stack.
pub const MAX_SOURCES: u32 = 8;
/// A quorum of one would be a single oracle with extra steps.
pub const MIN_QUORUM: u32 = 2;
/// Widest deviation band allowed: 2000 bps = 20%.
pub const MAX_DEVIATION_BPS: u32 = 2_000;
/// Longest `max_age` allowed for a feed: 7 days.
pub const MAX_AGE_LIMIT: u64 = 7 * 24 * 3_600;
/// Largest clock skew allowed: 1 hour.
pub const MAX_FUTURE_DRIFT: u64 = 3_600;
/// Storage lifetime: when under ~1 week of ledgers remain, extend to ~1 month.
const TTL_THRESHOLD: u32 = 100_000;
const TTL_EXTEND_TO: u32 = 500_000;
/// Highest output precision supported. Prices are also compared at this precision, so that few
/// output decimals can never round a disagreement away.
pub const MAX_DECIMALS: u32 = 18;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum GuardError {
    /// Configuration rejected: see `validate` for the rules.
    InvalidConfig = 1,
    /// Fewer than `min_sources` oracles returned a fresh, valid price.
    NotEnoughFreshSources = 2,
    /// Enough fresh prices, but fewer than `min_sources` agree with the median.
    SourcesDisagree = 3,
    /// The configuration was frozen and can never change again.
    ConfigFrozen = 4,
}

/// One oracle and how long its prices stay fresh.
///
/// The limit is per feed because oracles publish at very different speeds.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Feed {
    pub source: Source,
    /// A price from this source older than this many seconds is stale.
    pub max_age: u64,
}

/// Guard settings.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Config {
    /// Independent oracles: each contract may appear only once.
    pub sources: Vec<Feed>,
    /// A price this many seconds in the future (clock skew) is still accepted.
    pub max_future_drift: u64,
    /// Max distance from the median, in basis points (100 = 1%).
    pub max_deviation_bps: u32,
    /// Minimum number of fresh AND agreeing sources needed to answer.
    /// Must be at least 2 and a strict majority of `sources`.
    pub min_sources: u32,
    /// Decimals of every price the guard returns.
    pub decimals: u32,
}

/// Why a single source was or wasn't used.
#[contracttype]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Status {
    /// Fresh and within the deviation band: used in the answer.
    Used = 0,
    /// Could not be read (no data, wrong interface, call failed).
    Unavailable = 1,
    /// Older than the feed's `max_age`.
    Stale = 2,
    /// Timestamp too far in the future.
    FutureTimestamp = 3,
    /// Zero, negative, or overflowed while rescaling.
    InvalidPrice = 4,
    /// Fresh but too far from the median.
    Outlier = 5,
}

#[contracttype]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Verdict {
    Accepted = 0,
    RefusedNotEnoughFresh = 1,
    RefusedDisagreement = 2,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceReport {
    pub status: Status,
    /// Normalised to `Config::decimals`; 0 when unavailable.
    pub price: i128,
    /// Unix seconds; 0 when unavailable.
    pub timestamp: u64,
    /// Distance from the median in bps (0 when not computed).
    pub deviation_bps: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Report {
    pub verdict: Verdict,
    /// Guarded price (0 unless `Accepted`).
    pub price: i128,
    pub decimals: u32,
    /// Number of sources used in the final price.
    pub used: u32,
    /// Largest deviation among used sources, in bps.
    pub spread_bps: u32,
    /// Ledger time of the check.
    pub checked_at: u64,
    pub sources: Vec<SourceReport>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuardedPrice {
    pub price: i128,
    pub decimals: u32,
    /// Oldest timestamp among the sources used (worst-case freshness).
    pub timestamp: u64,
    pub used: u32,
    pub spread_bps: u32,
}

#[contracttype]
enum Key {
    Admin,
    Config,
    Frozen,
}

/// Emitted whenever the admin replaces the configuration.
#[contractevent(topics = ["config_changed"])]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfigChanged {
    #[topic]
    pub admin: Address,
    pub config: Config,
}

/// Emitted once, when the configuration becomes permanent.
#[contractevent(topics = ["config_frozen"])]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfigFrozen {
    #[topic]
    pub admin: Address,
}

#[contract]
pub struct PriceGuard;

#[contractimpl]
impl PriceGuard {
    pub fn __constructor(env: Env, admin: Address, config: Config) {
        validate(&env, &config);
        env.storage().instance().set(&Key::Admin, &admin);
        env.storage().instance().set(&Key::Config, &config);
        extend_ttl(&env);
    }

    /// Admin-only: replace the configuration. Fails once frozen.
    pub fn set_config(env: Env, config: Config) {
        let admin = require_unfrozen_admin(&env);
        validate(&env, &config);
        env.storage().instance().set(&Key::Config, &config);
        extend_ttl(&env);
        ConfigChanged { admin, config }.publish(&env);
    }

    /// Admin-only and irreversible: make the current configuration permanent.
    /// Afterwards nobody, the admin included, can change what this guard trusts.
    pub fn freeze(env: Env) {
        let admin = require_unfrozen_admin(&env);
        env.storage().instance().set(&Key::Frozen, &true);
        extend_ttl(&env);
        ConfigFrozen { admin }.publish(&env);
    }

    pub fn is_frozen(env: Env) -> bool {
        is_frozen(&env)
    }

    pub fn config(env: Env) -> Config {
        load_config(&env)
    }

    pub fn admin(env: Env) -> Address {
        env.storage().instance().get(&Key::Admin).unwrap()
    }

    /// The guarded price, or a typed refusal.
    pub fn get_price(env: Env) -> Result<GuardedPrice, GuardError> {
        extend_ttl(&env);
        let config = load_config(&env);
        let report = evaluate(&env, &config);
        match report.verdict {
            Verdict::Accepted => {
                let mut oldest = u64::MAX;
                for s in report.sources.iter() {
                    if s.status == Status::Used && s.timestamp < oldest {
                        oldest = s.timestamp;
                    }
                }
                Ok(GuardedPrice {
                    price: report.price,
                    decimals: report.decimals,
                    timestamp: oldest,
                    used: report.used,
                    spread_bps: report.spread_bps,
                })
            }
            Verdict::RefusedNotEnoughFresh => Err(GuardError::NotEnoughFreshSources),
            Verdict::RefusedDisagreement => Err(GuardError::SourcesDisagree),
        }
    }

    /// Full per-source breakdown. Never fails: refusals show up in `verdict`.
    pub fn report(env: Env) -> Report {
        let config = load_config(&env);
        evaluate(&env, &config)
    }
}

fn load_config(env: &Env) -> Config {
    env.storage().instance().get(&Key::Config).unwrap()
}

fn is_frozen(env: &Env) -> bool {
    env.storage().instance().get(&Key::Frozen).unwrap_or(false)
}

fn require_unfrozen_admin(env: &Env) -> Address {
    let admin: Address = env.storage().instance().get(&Key::Admin).unwrap();
    admin.require_auth();
    if is_frozen(env) {
        panic_with_error!(env, GuardError::ConfigFrozen);
    }
    admin
}

/// Keeps the contract and its settings from being archived while it is in use.
fn extend_ttl(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
}

/// Rejects settings that would quietly defeat the guard.
fn validate(env: &Env, c: &Config) {
    let n = c.sources.len();
    let ok = n <= MAX_SOURCES
        && c.min_sources >= MIN_QUORUM
        && c.min_sources <= n
        // Strict majority: a minority can never answer because the others are down.
        && c.min_sources * 2 > n
        && c.max_deviation_bps <= MAX_DEVIATION_BPS
        && c.max_future_drift <= MAX_FUTURE_DRIFT
        && c.decimals <= MAX_DECIMALS
        && c.sources
            .iter()
            .all(|f| f.max_age > 0 && f.max_age <= MAX_AGE_LIMIT)
        && all_contracts_distinct(&c.sources);
    if !ok {
        panic_with_error!(env, GuardError::InvalidConfig);
    }
}

/// One oracle listed twice would get two votes and could form its own quorum.
fn all_contracts_distinct(feeds: &Vec<Feed>) -> bool {
    feeds.iter().enumerate().all(|(i, a)| {
        feeds
            .iter()
            .skip(i + 1)
            .all(|b| a.source.contract() != b.source.contract())
    })
}

/// Core algorithm. Pure apart from cross-contract reads.
pub(crate) fn evaluate(env: &Env, c: &Config) -> Report {
    let now = env.ledger().timestamp();
    let n = c.sources.len() as usize;

    // Fixed-size scratch space (n <= MAX_SOURCES).
    let mut status = [Status::Unavailable; MAX_SOURCES as usize];
    let mut price = [0i128; MAX_SOURCES as usize];
    let mut ts = [0u64; MAX_SOURCES as usize];
    let mut dev = [0u32; MAX_SOURCES as usize];

    // 1. Read + freshness + sanity.
    let mut fresh = 0u32;
    for (i, feed) in c.sources.iter().enumerate() {
        let Some(r) = sources::read(env, &feed.source) else {
            status[i] = Status::Unavailable;
            continue;
        };
        ts[i] = r.timestamp;
        let scaled = sources::rescale(r.price, r.decimals, MAX_DECIMALS);
        match scaled {
            Some(p) if output(p, c) > 0 => price[i] = p,
            _ => {
                status[i] = Status::InvalidPrice;
                continue;
            }
        }
        if r.timestamp > now.saturating_add(c.max_future_drift) {
            status[i] = Status::FutureTimestamp;
        } else if now.saturating_sub(r.timestamp) > feed.max_age {
            status[i] = Status::Stale;
        } else {
            status[i] = Status::Used; // provisionally
            fresh += 1;
        }
    }

    let mut report = Report {
        verdict: Verdict::RefusedNotEnoughFresh,
        price: 0,
        decimals: c.decimals,
        used: 0,
        spread_bps: 0,
        checked_at: now,
        sources: Vec::new(env),
    };

    if fresh >= c.min_sources {
        // 2. Median of fresh prices.
        let m = median(&price, &status, n, Status::Used);

        // 3. Drop outliers.
        let mut agreeing = 0u32;
        for i in 0..n {
            if status[i] != Status::Used {
                continue;
            }
            dev[i] = deviation_bps(price[i], m);
            if dev[i] > c.max_deviation_bps {
                status[i] = Status::Outlier;
            } else {
                agreeing += 1;
            }
        }

        if agreeing >= c.min_sources {
            // 4. Final answer: median of the agreeing set.
            let final_price = median(&price, &status, n, Status::Used);
            let mut spread = 0u32;
            for i in 0..n {
                if status[i] == Status::Used {
                    dev[i] = deviation_bps(price[i], final_price);
                    if dev[i] > spread {
                        spread = dev[i];
                    }
                }
            }
            report.verdict = Verdict::Accepted;
            report.price = output(final_price, c);
            report.used = agreeing;
            report.spread_bps = spread;
        } else {
            report.verdict = Verdict::RefusedDisagreement;
        }
    }

    for i in 0..n {
        report.sources.push_back(SourceReport {
            status: status[i],
            price: output(price[i], c),
            timestamp: ts[i],
            deviation_bps: dev[i],
        });
    }
    report
}

/// From comparison precision down to the configured output decimals (`validate` caps them).
fn output(price: i128, c: &Config) -> i128 {
    price / 10i128.pow(MAX_DECIMALS - c.decimals)
}

/// Median of `values[i]` where `status[i] == want`. Caller guarantees at least one.
fn median(values: &[i128], status: &[Status], n: usize, want: Status) -> i128 {
    let mut buf = [0i128; MAX_SOURCES as usize];
    let mut k = 0usize;
    for i in 0..n {
        if status[i] == want {
            // insertion sort
            let v = values[i];
            let mut j = k;
            while j > 0 && buf[j - 1] > v {
                buf[j] = buf[j - 1];
                j -= 1;
            }
            buf[j] = v;
            k += 1;
        }
    }
    if k % 2 == 1 {
        buf[k / 2]
    } else {
        let a = buf[k / 2 - 1];
        let b = buf[k / 2];
        // overflow-safe average of two positives
        a / 2 + b / 2 + (a % 2 + b % 2) / 2
    }
}

/// |p - m| / m in basis points, saturating at u32::MAX.
fn deviation_bps(p: i128, m: i128) -> u32 {
    if m <= 0 {
        return u32::MAX;
    }
    let diff = if p > m { p - m } else { m - p };
    match diff.checked_mul(10_000) {
        Some(x) => {
            let bps = x / m;
            if bps > u32::MAX as i128 {
                u32::MAX
            } else {
                bps as u32
            }
        }
        None => u32::MAX,
    }
}
