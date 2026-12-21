//! # Pool Breaker
//!
//! A circuit breaker for Blend v2 pools that already exist.
//!
//! A Blend pool can never change its oracle, so an existing pool cannot switch to Guard Oracle.
//! It can change its admin. Hand the admin role to this contract and anyone may call `trip` when
//! the price the pool is using disagrees with a Price Guard for the same asset. Borrowing stops;
//! supplying, repaying, withdrawing and liquidating keep Blend's normal rules.
//!
//! * `trip` and `reset` need no permission: only the prices decide.
//! * `trip` sets Blend's *admin* on-ice status (2). Plain on-ice (3) would not hold, because
//!   anyone can lift it with the pool's own `update_status`.
//! * `reset` works once every watched asset agrees again and the cooldown has passed.
//! * The owner has one power: taking the admin role back with `release`.
//!
//! It is a race, not a wall. A loan taken before somebody calls `trip` goes through.
#![no_std]

use soroban_sdk::{
    contract, contractclient, contracterror, contractevent, contractimpl, contracttype,
    panic_with_error, Address, Env, Map,
};

const MAX_WATCHES: u32 = 16;
const MIN_DEVIATION_BPS: u32 = 50;
const MAX_DEVIATION_BPS: u32 = 5_000;
const MAX_COOLDOWN: u64 = 7 * 24 * 3600;

// Blend v2 pool statuses.
const ACTIVE: u32 = 1; // 0 is "admin active"; both allow borrowing
const ADMIN_ON_ICE: u32 = 2;
const ON_ICE: u32 = 3;

// --------------------------------------------------------------- external interfaces

/// SEP-40 asset identifier.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Asset {
    Stellar(Address),
    Other(soroban_sdk::Symbol),
}

/// SEP-40 price record.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PriceData {
    pub price: i128,
    pub timestamp: u64,
}

#[allow(dead_code)]
#[contractclient(name = "OracleClient")]
pub trait Oracle {
    fn decimals(env: Env) -> u32;
    fn lastprice(env: Env, asset: Asset) -> Option<PriceData>;
}

/// Mirror of `price_guard::GuardedPrice`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuardedPrice {
    pub price: i128,
    pub decimals: u32,
    pub timestamp: u64,
    pub used: u32,
    pub spread_bps: u32,
}

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum GuardError {
    InvalidConfig = 1,
    NotEnoughFreshSources = 2,
    SourcesDisagree = 3,
}

#[allow(dead_code)]
#[contractclient(name = "GuardClient")]
pub trait Guard {
    fn get_price(env: Env) -> Result<GuardedPrice, GuardError>;
}

/// Mirror of Blend v2's `PoolConfig`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PoolConfig {
    pub bstop_rate: u32,
    pub max_positions: u32,
    pub min_collateral: i128,
    pub oracle: Address,
    pub status: u32,
}

#[allow(dead_code)]
#[contractclient(name = "PoolClient")]
pub trait Pool {
    fn get_config(env: Env) -> PoolConfig;
    fn set_status(env: Env, pool_status: u32);
    fn update_status(env: Env) -> u32;
    fn propose_admin(env: Env, new_admin: Address);
    fn accept_admin(env: Env);
}

// --------------------------------------------------------------- types

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum BreakerError {
    InvalidConfig = 20,
    /// No guard is configured for this asset.
    NotWatched = 21,
    /// The prices do not justify pausing the pool.
    PricesAgree = 22,
    /// Borrowing is already paused by an admin, or the pool is frozen.
    AlreadyPaused = 23,
    /// The breaker did not pause this pool.
    NotTripped = 24,
    /// `reset` was called before the cooldown passed.
    CoolingDown = 25,
    /// `reset` needs every watched asset to agree with its guard.
    StillDisagree = 26,
}

/// What comparing the pool's price with the guard's says about one asset.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Check {
    /// Within the limit. Carries the difference in basis points.
    Agrees(u32),
    /// The pool's price is this many basis points away from the guarded price.
    Deviates(u32),
    /// The guard's own sources disagree, so no price can be trusted.
    SourcesDisagree,
    /// One side has no usable price. Not evidence of a bad price, so it cannot trip the
    /// breaker, but it does block `reset`.
    Unknown,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Config {
    pub owner: Address,
    pub pool: Address,
    /// Reserve token -> Price Guard for that token.
    pub guards: Map<Address, Address>,
    pub max_deviation_bps: u32,
    /// Seconds between `trip` and the earliest `reset`.
    pub cooldown: u64,
}

#[contracttype]
enum Key {
    Config,
    TrippedAt,
}

/// Borrowing was paused because of `asset`.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tripped {
    #[topic]
    pub pool: Address,
    #[topic]
    pub asset: Address,
    pub check: Check,
}

/// The pause was lifted; `status` is what Blend's own rules then chose.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reset {
    #[topic]
    pub pool: Address,
    pub status: u32,
}

/// The owner offered the pool's admin role to `new_admin`.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Released {
    #[topic]
    pub pool: Address,
    pub new_admin: Address,
}

// --------------------------------------------------------------- contract

#[contract]
pub struct PoolBreaker;

#[contractimpl]
impl PoolBreaker {
    /// The settings are permanent: to change them, `release` the pool to a new breaker.
    pub fn __constructor(env: Env, config: Config) {
        if config.guards.is_empty()
            || config.guards.len() > MAX_WATCHES
            || !(MIN_DEVIATION_BPS..=MAX_DEVIATION_BPS).contains(&config.max_deviation_bps)
            || config.cooldown > MAX_COOLDOWN
        {
            panic_with_error!(&env, BreakerError::InvalidConfig);
        }
        env.storage().instance().set(&Key::Config, &config);
        extend_ttl(&env);
    }

    /// Take over the pool, after its admin called `propose_admin` with this contract's address.
    pub fn accept_admin(env: Env) {
        PoolClient::new(&env, &config(&env).pool).accept_admin();
        extend_ttl(&env);
    }

    /// Anyone: pause borrowing because the pool's price for `asset` cannot be trusted.
    pub fn trip(env: Env, asset: Address) -> Check {
        let config = config(&env);
        let pool = PoolClient::new(&env, &config.pool);
        let pool_config = pool.get_config();
        // Ask the pool, not our own record of the last trip: Blend's backstop rules or a former
        // admin may have reopened it since. Statuses above on-ice are stricter; never loosen them.
        let pausable = pool_config.status <= ACTIVE || pool_config.status == ON_ICE;
        if !pausable {
            panic_with_error!(&env, BreakerError::AlreadyPaused);
        }
        let check = compare(&env, &config, &pool_config.oracle, &asset);
        if !matches!(check, Check::Deviates(_) | Check::SourcesDisagree) {
            panic_with_error!(&env, BreakerError::PricesAgree);
        }
        pool.set_status(&ADMIN_ON_ICE);
        let now = env.ledger().timestamp();
        env.storage().instance().set(&Key::TrippedAt, &now);
        extend_ttl(&env);
        Tripped {
            pool: config.pool,
            asset,
            check: check.clone(),
        }
        .publish(&env);
        check
    }

    /// Anyone: lift the breaker's own pause once all prices agree and the cooldown is over.
    /// Hands the decision back to Blend's backstop rules and returns the resulting status.
    pub fn reset(env: Env) -> u32 {
        let Some(at) = tripped_at(&env) else {
            panic_with_error!(&env, BreakerError::NotTripped);
        };
        let config = config(&env);
        if env.ledger().timestamp() < at.saturating_add(config.cooldown) {
            panic_with_error!(&env, BreakerError::CoolingDown);
        }
        let pool = PoolClient::new(&env, &config.pool);
        let PoolConfig { oracle, status, .. } = pool.get_config();
        for asset in config.guards.keys() {
            if !matches!(compare(&env, &config, &oracle, &asset), Check::Agrees(_)) {
                panic_with_error!(&env, BreakerError::StillDisagree);
            }
        }
        env.storage().instance().remove(&Key::TrippedAt);
        let status = if status == ADMIN_ON_ICE {
            // `update_status` cannot reopen an admin status, so step down to plain on-ice first.
            pool.set_status(&ON_ICE);
            pool.update_status()
        } else {
            status // the pool has moved on since the trip: only forget our pause
        };
        extend_ttl(&env);
        Reset {
            pool: config.pool,
            status,
        }
        .publish(&env);
        status
    }

    /// Owner-only: offer the pool's admin role to `new_admin`, who must accept it on the pool.
    pub fn release(env: Env, new_admin: Address) {
        let config = config(&env);
        config.owner.require_auth();
        PoolClient::new(&env, &config.pool).propose_admin(&new_admin);
        Released {
            pool: config.pool,
            new_admin,
        }
        .publish(&env);
    }

    /// Read-only: would `trip(asset)` work right now, and why?
    pub fn check(env: Env, asset: Address) -> Check {
        let config = config(&env);
        let oracle = PoolClient::new(&env, &config.pool).get_config().oracle;
        compare(&env, &config, &oracle, &asset)
    }

    /// A trip has not been reset yet. The pool's own status says whether borrowing is paused.
    pub fn is_tripped(env: Env) -> bool {
        is_tripped(&env)
    }

    pub fn config(env: Env) -> Config {
        config(&env)
    }
}

fn compare(env: &Env, config: &Config, oracle: &Address, asset: &Address) -> Check {
    let Some(guard) = config.guards.get(asset.clone()) else {
        panic_with_error!(env, BreakerError::NotWatched);
    };
    let guarded = match GuardClient::new(env, &guard).try_get_price() {
        Ok(Ok(p)) => p,
        Err(Ok(GuardError::SourcesDisagree)) => return Check::SourcesDisagree,
        _ => return Check::Unknown,
    };
    let oracle = OracleClient::new(env, oracle);
    let (used, decimals) = match (
        oracle.try_lastprice(&Asset::Stellar(asset.clone())),
        oracle.try_decimals(),
    ) {
        (Ok(Ok(Some(p))), Ok(Ok(d))) if p.price > 0 => (p.price, d),
        _ => return Check::Unknown,
    };
    match deviation_bps(used, decimals, guarded.price, guarded.decimals) {
        bps if bps > config.max_deviation_bps => Check::Deviates(bps),
        bps => Check::Agrees(bps),
    }
}

/// Distance of `price` from `reference` in basis points of `reference`. Values too large to
/// compare count as the largest possible distance.
fn deviation_bps(price: i128, decimals: u32, reference: i128, reference_decimals: u32) -> u32 {
    let common = decimals.max(reference_decimals);
    let scale = |v: i128, d: u32| v.checked_mul(10i128.checked_pow(common - d)?);
    let bps = || {
        let p = scale(price, decimals)?;
        let r = scale(reference, reference_decimals)?;
        p.checked_sub(r)?
            .checked_abs()?
            .checked_mul(10_000)?
            .checked_div(r)
    };
    bps()
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(u32::MAX)
}

fn config(env: &Env) -> Config {
    env.storage().instance().get(&Key::Config).unwrap()
}

fn tripped_at(env: &Env) -> Option<u64> {
    env.storage().instance().get(&Key::TrippedAt)
}

fn is_tripped(env: &Env) -> bool {
    tripped_at(env).is_some()
}

/// Keeps the contract from being archived: under ~1 week left, extend to ~1 month.
fn extend_ttl(env: &Env) {
    env.storage().instance().extend_ttl(100_000, 500_000);
}

#[cfg(test)]
mod test {
    use super::deviation_bps;

    #[test]
    fn deviation_handles_decimals_and_extremes() {
        assert_eq!(deviation_bps(100, 2, 1_0000000, 7), 0);
        assert_eq!(deviation_bps(105, 2, 1_0000000, 7), 500);
        assert_eq!(deviation_bps(95, 2, 1_0000000, 7), 500);
        assert_eq!(deviation_bps(1, 2, 1_0000000, 7), 9_900);
        assert_eq!(deviation_bps(i128::MAX, 7, 1, 18), u32::MAX);
        assert_eq!(deviation_bps(1, u32::MAX, 1, 0), u32::MAX);
        assert_eq!(deviation_bps(1, 0, 0, 0), u32::MAX);
    }
}
