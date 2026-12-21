#![cfg(test)]
extern crate std;

use crate::sources::{ProxyReadError, Round};
use crate::*;
use mock_oracle::{Asset as MockAsset, MockOracle, MockOracleClient};
use soroban_sdk::{
    contract, contractimpl, contracttype,
    testutils::{Address as _, Events as _, Ledger},
    Address, BytesN, Env, Symbol, I256, U256,
};

const NOW: u64 = 1_766_000_000; // a fixed ledger time
const D14: i128 = 100_000_000_000_000; // 10^14
const BTC_PRICE: i128 = 100_000 * D14; // $100,000 at 14 decimals

// ---------------------------------------------------------------- test doubles

/// RedStone-style single feed, matching the deployed testnet interface:
/// price as U256, timestamp in MILLISECONDS, `decimals() -> u64`.
#[contract]
pub struct FakeRedStone;

#[contracttype]
enum RsKey {
    Price,
    Ts,
}

#[contractimpl]
impl FakeRedStone {
    pub fn set(env: Env, price: u128, ts_ms: u64) {
        env.storage().instance().set(&RsKey::Price, &price);
        env.storage().instance().set(&RsKey::Ts, &ts_ms);
    }
    pub fn read_price_and_timestamp(env: Env) -> (U256, u64) {
        let p: u128 = env.storage().instance().get(&RsKey::Price).unwrap();
        let t: u64 = env.storage().instance().get(&RsKey::Ts).unwrap();
        (U256::from_u128(&env, p), t)
    }
    pub fn decimals(_env: Env) -> u64 {
        8
    }
}

/// Chainlink-style proxy: answer as I256 at 18 decimals, keyed by data_id.
#[contract]
pub struct FakeChainlink;

#[contracttype]
enum ClKey {
    Round(BytesN<32>),
}

#[contractimpl]
impl FakeChainlink {
    pub fn set(env: Env, data_id: BytesN<32>, answer: i128, ts: u64) {
        let r = Round {
            answer: I256::from_i128(&env, answer),
            round_id: 1,
            timestamp: ts,
        };
        env.storage().instance().set(&ClKey::Round(data_id), &r);
    }
    pub fn latest_round(
        env: Env,
        data_id: BytesN<32>,
        decimals: u32,
    ) -> Result<Round, ProxyReadError> {
        if decimals != 18 {
            return Err(ProxyReadError::InvalidDecimals);
        }
        env.storage()
            .instance()
            .get(&ClKey::Round(data_id))
            .ok_or(ProxyReadError::NoDataPresent)
    }
}

// ---------------------------------------------------------------- helpers

struct Setup {
    env: Env,
    admin: Address,
    oracles: std::vec::Vec<Address>,
}

fn btc(env: &Env) -> Asset {
    Asset::Other(Symbol::new(env, "BTC"))
}

fn mock_btc(env: &Env) -> MockAsset {
    MockAsset::Other(Symbol::new(env, "BTC"))
}

fn setup(n: usize, decimals: u32) -> Setup {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = NOW);
    let admin = Address::generate(&env);
    let mut oracles = std::vec::Vec::new();
    for _ in 0..n {
        oracles.push(env.register(MockOracle, (&admin, decimals)));
    }
    Setup {
        env,
        admin,
        oracles,
    }
}

fn feed(source: Source) -> Feed {
    Feed {
        source,
        max_age: 600,
    }
}

fn config(s: &Setup, min_sources: u32) -> Config {
    let mut sources = Vec::new(&s.env);
    for id in &s.oracles {
        sources.push_back(feed(Source::Sep40(id.clone(), btc(&s.env))));
    }
    Config {
        sources,
        max_future_drift: 60,
        max_deviation_bps: 200, // 2%
        min_sources,
        decimals: 14,
    }
}

fn guard<'a>(s: &'a Setup, c: &Config) -> PriceGuardClient<'a> {
    let id = s.env.register(PriceGuard, (&s.admin, c.clone()));
    PriceGuardClient::new(&s.env, &id)
}

fn set(s: &Setup, i: usize, price: i128, ts: u64) {
    MockOracleClient::new(&s.env, &s.oracles[i]).set_price(&mock_btc(&s.env), &price, &ts);
}

// ---------------------------------------------------------------- happy paths

#[test]
fn three_agreeing_sources_return_the_median() {
    let s = setup(3, 14);
    set(&s, 0, BTC_PRICE, NOW - 10);
    set(&s, 1, BTC_PRICE + D14 * 50, NOW - 20); // +$50
    set(&s, 2, BTC_PRICE - D14 * 30, NOW - 30); // -$30
    let g = guard(&s, &config(&s, 2));

    let p = g.get_price();
    assert_eq!(p.price, BTC_PRICE);
    assert_eq!(p.used, 3);
    assert_eq!(p.decimals, 14);
    assert_eq!(p.timestamp, NOW - 30, "reports the OLDEST used timestamp");
    assert_eq!(p.spread_bps, 5, "$50 on $100k = 5 bps");
}

#[test]
fn even_number_of_sources_averages_the_middle_two() {
    let s = setup(2, 14);
    set(&s, 0, 100 * D14, NOW);
    set(&s, 1, 101 * D14, NOW);
    let g = guard(&s, &config(&s, 2));
    assert_eq!(g.get_price().price, 100 * D14 + D14 / 2);
}

#[test]
fn different_decimals_are_normalised() {
    let s = setup(2, 14);
    // replace oracle 1 with a 7-decimal oracle
    let seven = s.env.register(MockOracle, (&s.admin, 7u32));
    let seven_client = MockOracleClient::new(&s.env, &seven);
    seven_client.set_price(&mock_btc(&s.env), &(100_000 * 10_000_000i128), &NOW);
    set(&s, 0, BTC_PRICE, NOW);

    let mut c = config(&s, 2);
    c.sources.set(1, feed(Source::Sep40(seven, btc(&s.env))));
    let g = guard(&s, &c);
    assert_eq!(g.get_price().price, BTC_PRICE);
}

// ---------------------------------------------------------------- refusals

#[test]
fn one_stale_source_is_ignored_but_price_still_served() {
    let s = setup(3, 14);
    set(&s, 0, BTC_PRICE, NOW);
    set(&s, 1, BTC_PRICE, NOW);
    set(&s, 2, BTC_PRICE, NOW - 3_600); // 1 hour old
    let g = guard(&s, &config(&s, 2));

    let r = g.report();
    assert_eq!(r.verdict, Verdict::Accepted);
    assert_eq!(r.used, 2);
    assert_eq!(r.sources.get(2).unwrap().status, Status::Stale);
}

#[test]
fn too_many_stale_sources_are_refused() {
    let s = setup(3, 14);
    set(&s, 0, BTC_PRICE, NOW);
    set(&s, 1, BTC_PRICE, NOW - 3_600);
    set(&s, 2, BTC_PRICE, NOW - 7_200);
    let g = guard(&s, &config(&s, 2));

    assert_eq!(
        g.try_get_price(),
        Err(Ok(GuardError::NotEnoughFreshSources))
    );
    assert_eq!(g.report().verdict, Verdict::RefusedNotEnoughFresh);
}

#[test]
fn a_manipulated_source_is_voted_out() {
    let s = setup(3, 14);
    set(&s, 0, BTC_PRICE, NOW);
    set(&s, 1, BTC_PRICE + D14 * 20, NOW);
    set(&s, 2, BTC_PRICE * 3 / 2, NOW); // +50% pump on one oracle
    let g = guard(&s, &config(&s, 2));

    let r = g.report();
    assert_eq!(r.verdict, Verdict::Accepted);
    assert_eq!(r.sources.get(2).unwrap().status, Status::Outlier);
    assert!(r.sources.get(2).unwrap().deviation_bps >= 4_900);
    assert_eq!(r.used, 2);
    // final price is the median of the two honest feeds
    assert_eq!(r.price, BTC_PRICE + D14 * 10);
}

#[test]
fn two_disagreeing_sources_are_refused() {
    let s = setup(2, 14);
    set(&s, 0, BTC_PRICE, NOW);
    set(&s, 1, BTC_PRICE * 11 / 10, NOW); // 10% apart
    let g = guard(&s, &config(&s, 2));

    assert_eq!(g.try_get_price(), Err(Ok(GuardError::SourcesDisagree)));
    let r = g.report();
    assert_eq!(r.verdict, Verdict::RefusedDisagreement);
    assert_eq!(r.price, 0, "no price leaks out of a refusal");
}

#[test]
fn missing_data_counts_as_unavailable() {
    let s = setup(3, 14);
    set(&s, 0, BTC_PRICE, NOW);
    set(&s, 1, BTC_PRICE, NOW);
    // oracle 2 never set
    let g = guard(&s, &config(&s, 2));
    let r = g.report();
    assert_eq!(r.verdict, Verdict::Accepted);
    assert_eq!(r.sources.get(2).unwrap().status, Status::Unavailable);

    // and with min_sources = 3 the guard refuses
    let g3 = guard(&s, &config(&s, 3));
    assert_eq!(
        g3.try_get_price(),
        Err(Ok(GuardError::NotEnoughFreshSources))
    );
}

#[test]
fn future_timestamps_are_rejected() {
    let s = setup(3, 14);
    set(&s, 0, BTC_PRICE, NOW);
    set(&s, 1, BTC_PRICE, NOW);
    set(&s, 2, BTC_PRICE, NOW + 3_600);
    let g = guard(&s, &config(&s, 2));
    assert_eq!(
        g.report().sources.get(2).unwrap().status,
        Status::FutureTimestamp
    );
}

#[test]
fn zero_or_negative_prices_are_invalid() {
    let s = setup(3, 14);
    set(&s, 0, BTC_PRICE, NOW);
    set(&s, 1, 0, NOW);
    set(&s, 2, -BTC_PRICE, NOW);
    let g = guard(&s, &config(&s, 2));
    let r = g.report();
    assert_eq!(r.sources.get(1).unwrap().status, Status::InvalidPrice);
    assert_eq!(r.sources.get(2).unwrap().status, Status::InvalidPrice);
    assert_eq!(r.verdict, Verdict::RefusedNotEnoughFresh);
}

#[test]
fn wrong_interface_is_unavailable_not_a_crash() {
    let s = setup(3, 14);
    for i in 0..3 {
        set(&s, i, BTC_PRICE, NOW);
    }
    let mut c = config(&s, 3);
    // Point a "Chainlink" source at a SEP-40 oracle: wrong interface.
    let sep40 = s.env.register(MockOracle, (&s.admin, 14u32));
    c.sources.push_back(feed(Source::Chainlink(
        sep40,
        BytesN::from_array(&s.env, &[1; 32]),
    )));
    // Point a "RedStone" source at an address with no contract at all.
    c.sources
        .push_back(feed(Source::RedStoneFeed(Address::generate(&s.env))));
    let g = guard(&s, &c);
    let r = g.report();
    assert_eq!(r.verdict, Verdict::Accepted);
    assert_eq!(r.sources.get(3).unwrap().status, Status::Unavailable);
    assert_eq!(r.sources.get(4).unwrap().status, Status::Unavailable);
}

// ---------------------------------------------------------------- other oracle families

#[test]
fn reads_redstone_and_chainlink_formats() {
    let s = setup(1, 14);
    set(&s, 0, BTC_PRICE, NOW - 5);

    let rs = s.env.register(FakeRedStone, ());
    FakeRedStoneClient::new(&s.env, &rs).set(&(100_010u128 * 100_000_000), &((NOW - 2) * 1000)); // 8 dec, ms

    let cl = s.env.register(FakeChainlink, ());
    let data_id = BytesN::from_array(&s.env, &[7; 32]);
    let e18: i128 = 1_000_000_000_000_000_000;
    FakeChainlinkClient::new(&s.env, &cl).set(&data_id, &(99_990 * e18), &(NOW - 1));

    let mut c = config(&s, 3);
    c.sources.push_back(feed(Source::RedStoneFeed(rs)));
    c.sources.push_back(feed(Source::Chainlink(cl, data_id)));
    let g = guard(&s, &c);

    let r = g.report();
    assert_eq!(r.verdict, Verdict::Accepted, "{:?}", r);
    assert_eq!(r.used, 3);
    assert_eq!(r.sources.get(1).unwrap().price, 100_010 * D14);
    assert_eq!(
        r.sources.get(1).unwrap().timestamp,
        NOW - 2,
        "ms converted to seconds"
    );
    assert_eq!(r.sources.get(2).unwrap().price, 99_990 * D14);
    assert_eq!(r.price, BTC_PRICE);
}

#[test]
fn chainlink_without_data_is_unavailable() {
    let s = setup(2, 14);
    set(&s, 0, BTC_PRICE, NOW);
    set(&s, 1, BTC_PRICE, NOW);
    let cl = s.env.register(FakeChainlink, ());
    let mut c = config(&s, 2);
    c.sources.push_back(feed(Source::Chainlink(
        cl,
        BytesN::from_array(&s.env, &[9; 32]),
    )));
    let g = guard(&s, &c);
    assert_eq!(
        g.report().sources.get(2).unwrap().status,
        Status::Unavailable
    );
}

// ---------------------------------------------------------------- config + admin

#[test]
fn invalid_configs_are_rejected() {
    let s = setup(2, 14);
    let base = config(&s, 2);

    let mut bad = std::vec::Vec::new();
    let mut c = base.clone();
    c.min_sources = 3; // more than sources
    bad.push(c);
    let mut c = base.clone();
    c.min_sources = 0;
    bad.push(c);
    let mut c = base.clone();
    c.max_deviation_bps = MAX_DEVIATION_BPS + 1;
    bad.push(c);
    let mut c = base.clone();
    c.decimals = 19;
    bad.push(c);
    let mut c = base.clone();
    c.max_future_drift = MAX_FUTURE_DRIFT + 1;
    bad.push(c);
    for max_age in [0, MAX_AGE_LIMIT + 1] {
        let mut c = base.clone();
        let source = c.sources.get(0).unwrap().source;
        c.sources.set(0, Feed { source, max_age });
        bad.push(c);
    }
    let mut c = base.clone();
    c.min_sources = 1; // a single oracle must never be enough
    bad.push(c);
    let mut c = base.clone();
    c.sources = Vec::new(&s.env);
    bad.push(c);

    let g = guard(&s, &base);
    for c in bad {
        assert_eq!(
            g.try_set_config(&c),
            Err(Ok(soroban_sdk::Error::from_contract_error(1)))
        );
    }
}

#[test]
fn only_admin_can_change_config() {
    let s = setup(2, 14);
    let c = config(&s, 2);
    let g = guard(&s, &c);
    s.env.set_auths(&[]); // stop mocking auth
    assert!(g.try_set_config(&c).is_err());
}

#[test]
fn rescale_math() {
    use crate::sources::rescale;
    assert_eq!(rescale(123, 2, 2), Some(123));
    assert_eq!(rescale(123, 2, 4), Some(12_300));
    assert_eq!(rescale(12_345, 4, 2), Some(123));
    assert_eq!(rescale(i128::MAX, 0, 18), None);
}

// ---------------------------------------------------------------- attacks on the settings

fn assert_rejected(s: &Setup, c: &Config) {
    let g = guard(s, &config(s, s.oracles.len() as u32));
    assert_eq!(
        g.try_set_config(c),
        Err(Ok(soroban_sdk::Error::from_contract_error(
            GuardError::InvalidConfig as u32
        )))
    );
}

#[test]
fn one_oracle_listed_twice_cannot_form_a_quorum() {
    let s = setup(2, 14);
    let mut c = config(&s, 2);
    c.sources.push_back(c.sources.get(1).unwrap());
    assert_rejected(&s, &c);

    // The same contract behind a different asset name or adapter is still one oracle.
    let mut c = config(&s, 2);
    let eth = Asset::Other(Symbol::new(&s.env, "ETH"));
    c.sources
        .push_back(feed(Source::Sep40(s.oracles[1].clone(), eth)));
    assert_rejected(&s, &c);
    let mut c = config(&s, 2);
    c.sources
        .push_back(feed(Source::RedStoneFeed(s.oracles[1].clone())));
    assert_rejected(&s, &c);
}

#[test]
#[should_panic(expected = "Error(Contract, #1)")]
fn the_constructor_enforces_the_same_rules() {
    let s = setup(1, 14);
    guard(&s, &config(&s, 1));
}

#[test]
fn a_minority_cannot_answer_while_the_others_are_down() {
    let s = setup(5, 14);
    // 2 of 5 (and 2 of 4) are not a majority.
    assert_rejected(&s, &config(&s, 2));
    let mut four = config(&s, 2);
    four.sources.pop_back();
    assert_rejected(&s, &four);

    // With 3 of 5, two pumped feeds cannot speak for three stale ones.
    let g = guard(&s, &config(&s, 3));
    for i in 0..3 {
        set(&s, i, BTC_PRICE, NOW - 7_200);
    }
    set(&s, 3, BTC_PRICE * 10, NOW);
    set(&s, 4, BTC_PRICE * 10, NOW);
    assert_eq!(
        g.try_get_price(),
        Err(Ok(GuardError::NotEnoughFreshSources))
    );
}

#[test]
fn each_feed_has_its_own_age_limit() {
    let s = setup(3, 14);
    let mut c = config(&s, 2);
    let slow = c.sources.get(2).unwrap().source;
    c.sources.set(
        2,
        Feed {
            source: slow,
            max_age: 7_200,
        },
    );
    let g = guard(&s, &c);
    set(&s, 0, BTC_PRICE, NOW - 600); // exactly at its limit
    set(&s, 1, BTC_PRICE, NOW - 601); // one second past
    set(&s, 2, BTC_PRICE, NOW - 7_200); // slow feed, longer limit
    let r = g.report();
    assert_eq!(r.sources.get(0).unwrap().status, Status::Used);
    assert_eq!(r.sources.get(1).unwrap().status, Status::Stale);
    assert_eq!(r.sources.get(2).unwrap().status, Status::Used);
}

#[test]
fn a_frozen_guard_can_never_be_changed() {
    let s = setup(3, 14);
    let c = config(&s, 2);
    let g = guard(&s, &c);
    assert!(!g.is_frozen());

    g.set_config(&c);
    assert_eq!(s.env.events().all().events().len(), 1, "change is public");
    g.freeze();
    assert_eq!(s.env.events().all().events().len(), 1, "freeze is public");
    assert!(g.is_frozen());

    let frozen = Err(Ok(soroban_sdk::Error::from_contract_error(
        GuardError::ConfigFrozen as u32,
    )));
    assert_eq!(g.try_set_config(&config(&s, 3)), frozen);
    assert_eq!(g.try_freeze(), frozen);
    assert_eq!(g.config(), c);
}

#[test]
fn only_admin_can_freeze() {
    let s = setup(2, 14);
    let g = guard(&s, &config(&s, 2));
    s.env.set_auths(&[]);
    assert!(g.try_freeze().is_err());
    assert!(!g.is_frozen());
}

// ---------------------------------------------------------------- hostile oracle data

/// Two honest oracles plus one returning `price`, `decimals`, `ts`.
fn with_hostile_oracle(decimals: u32, price: i128, ts: u64) -> GuardedPrice {
    let s = setup(2, 14);
    set(&s, 0, BTC_PRICE, NOW);
    set(&s, 1, BTC_PRICE, NOW);
    let evil = s.env.register(MockOracle, (&s.admin, decimals));
    MockOracleClient::new(&s.env, &evil).set_price(&mock_btc(&s.env), &price, &ts);
    let mut c = config(&s, 2);
    c.sources.push_back(feed(Source::Sep40(evil, btc(&s.env))));
    guard(&s, &c).get_price()
}

#[test]
fn extreme_values_neither_crash_nor_move_the_price() {
    assert_eq!(with_hostile_oracle(14, i128::MAX, NOW).price, BTC_PRICE);
    assert_eq!(with_hostile_oracle(14, i128::MIN, NOW).price, BTC_PRICE);
    assert_eq!(with_hostile_oracle(14, BTC_PRICE, u64::MAX).used, 2);
    for decimals in [19, 38, 39, 255, u32::MAX] {
        assert_eq!(
            with_hostile_oracle(decimals, BTC_PRICE, NOW).price,
            BTC_PRICE
        );
    }
}

#[test]
fn an_even_split_is_refused() {
    let s = setup(4, 14);
    for i in 0..4 {
        set(&s, i, if i < 2 { BTC_PRICE } else { BTC_PRICE * 2 }, NOW);
    }
    let g = guard(&s, &config(&s, 3));
    assert_eq!(g.try_get_price(), Err(Ok(GuardError::SourcesDisagree)));
}

/// Known limit, kept as a test so nobody mistakes it for a guarantee:
/// a median follows the majority, so two colluding oracles of three win.
#[test]
fn known_limit_a_colluding_majority_wins() {
    let s = setup(3, 14);
    set(&s, 0, BTC_PRICE, NOW);
    set(&s, 1, BTC_PRICE * 10, NOW);
    set(&s, 2, BTC_PRICE * 10, NOW);
    let g = guard(&s, &config(&s, 2));
    assert_eq!(g.get_price().price, BTC_PRICE * 10);
}

// ---------------------------------------------------------------- self-review, December 2026

/// Finding 2. A guard set up with few decimals must not round a disagreement away.
/// $1.06 and $1.94 are both "1" at zero decimals.
#[test]
fn low_output_decimals_do_not_hide_a_disagreement() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = NOW);
    let admin = Address::generate(&env);
    let btc = Symbol::new(&env, "BTC");
    let mut sources = Vec::new(&env);
    for p in [1_0600000i128, 1_9400000] {
        let id = env.register(MockOracle, (&admin, 7u32));
        MockOracleClient::new(&env, &id).set_price(&MockAsset::Other(btc.clone()), &p, &NOW);
        sources.push_back(Feed {
            source: Source::Sep40(id, Asset::Other(btc.clone())),
            max_age: 600,
        });
    }
    let config = Config {
        sources,
        max_future_drift: 60,
        max_deviation_bps: 200,
        min_sources: 2,
        decimals: 0,
    };
    let guard = PriceGuardClient::new(&env, &env.register(PriceGuard, (&admin, config)));
    assert_eq!(guard.try_get_price(), Err(Ok(GuardError::SourcesDisagree)),);
}

/// Random oracles, random lies. While honest fresh sources outnumber the liars, no answer may
/// leave the honest price by more than the allowed band, and refusing is always allowed.
#[test]
fn random_lies_never_move_the_price_out_of_the_band() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut rnd = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let (mut answered, mut refused) = (0, 0);
    for _ in 0..300 {
        let env = Env::default();
        env.mock_all_auths();
        env.cost_estimate().budget().reset_unlimited();
        env.ledger().with_mut(|l| l.timestamp = NOW);
        let admin = Address::generate(&env);
        let btc = Symbol::new(&env, "BTC");
        let n = 3 + rnd(6) as u32; // 3..=8 sources
        let quorum = n / 2 + 1;
        let liars = rnd((n - quorum + 1) as u64) as u32;
        let honest = 1_000_000 + rnd(1_000_000_000_000) as i128; // 7 decimals
        let mut sources = Vec::new(&env);
        for i in 0..n {
            let (price, ts) = if i < liars {
                let lie = match rnd(6) {
                    0 => 0,
                    1 => -honest,
                    2 => i128::MAX,
                    3 => 1,
                    4 => honest * 103 / 100, // just past the band
                    _ => 1 + rnd(u64::MAX) as i128,
                };
                (
                    lie,
                    [NOW, NOW - 601, NOW + 61, 0, u64::MAX][rnd(5) as usize],
                )
            } else {
                // honest feeds differ by up to 0.2% and may be stale
                let p = honest + honest * (rnd(41) as i128 - 20) / 10_000;
                (
                    p,
                    if rnd(5) == 0 {
                        NOW - 5_000
                    } else {
                        NOW - rnd(600)
                    },
                )
            };
            let id = env.register(MockOracle, (&admin, 7u32));
            MockOracleClient::new(&env, &id).set_price(&MockAsset::Other(btc.clone()), &price, &ts);
            sources.push_back(Feed {
                source: Source::Sep40(id, Asset::Other(btc.clone())),
                max_age: 600,
            });
        }
        let config = Config {
            sources,
            max_future_drift: 60,
            max_deviation_bps: 200,
            min_sources: quorum,
            decimals: 7,
        };
        let guard = PriceGuardClient::new(&env, &env.register(PriceGuard, (&admin, config)));
        match guard.try_get_price() {
            Ok(Ok(p)) => {
                answered += 1;
                let off = (p.price - honest).abs() * 10_000 / honest;
                assert!(off <= 220, "{off} bps off: {n} sources, {liars} liars");
                assert!(p.used >= quorum);
                assert!(p.timestamp >= NOW - 600 && p.timestamp <= NOW + 60);
            }
            Err(Ok(_)) => refused += 1,
            other => panic!("neither a price nor a typed refusal: {other:?}"),
        }
    }
    assert!(answered > 60 && refused > 20, "{answered} / {refused}");
}

#[test]
fn median_matches_a_sorted_reference() {
    use Status::{Stale, Used};
    let mut seed = 88_172_645_463_325_252u64;
    for round in 0..4_000usize {
        let (mut v, mut st, mut kept) = ([0i128; 8], [Stale; 8], std::vec::Vec::new());
        for i in 0..8 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            v[i] = 1 + (seed % if round % 2 == 0 { 9 } else { u64::MAX }) as i128;
            if i == 0 || seed & 0x1_0000 != 0 {
                st[i] = Used;
                kept.push(v[i]);
            }
        }
        kept.sort();
        let k = kept.len();
        let want = if k % 2 == 1 {
            kept[k / 2]
        } else {
            (kept[k / 2 - 1] + kept[k / 2]) / 2
        };
        assert_eq!(median(&v, &st, 8, Used), want, "{kept:?}");
    }
    // two values whose sum does not fit in an i128
    let mut v = [0i128; 8];
    v[0] = i128::MAX;
    v[1] = i128::MAX - 2;
    let mut st = [Stale; 8];
    st[0] = Used;
    st[1] = Used;
    assert_eq!(median(&v, &st, 8, Used), i128::MAX - 1);
}

#[test]
fn deviation_and_unit_boundaries_are_exact() {
    use crate::sources::{rescale, to_seconds};
    assert_eq!(deviation_bps(10_200, 10_000), 200);
    assert_eq!(deviation_bps(9_800, 10_000), 200);
    assert_eq!(deviation_bps(1, 0), u32::MAX);
    assert_eq!(deviation_bps(i128::MAX, 1), u32::MAX);
    assert_eq!(deviation_bps(1_000_000_000_000, 1), u32::MAX); // fits an i128, not a u32
    assert_eq!(deviation_bps(u32::MAX as i128, 10_000), u32::MAX - 10_000);
    assert_eq!(to_seconds(100_000_000_000), 100_000_000_000);
    assert_eq!(to_seconds(100_000_001_000), 100_000_001);
    assert_eq!(rescale(12_345, 4, 2), Some(123));
    assert_eq!(rescale(12_345, 2, 4), Some(1_234_500));
    assert_eq!(rescale(1, 60, 18), None);
}

#[test]
fn reading_the_price_keeps_the_guard_alive() {
    use soroban_sdk::testutils::storage::Instance as _;
    let s = setup(3, 14);
    for i in 0..3 {
        set(&s, i, BTC_PRICE, NOW);
    }
    let g = guard(&s, &config(&s, 2));
    s.env.ledger().with_mut(|l| l.sequence_number += 450_000);
    g.get_price();
    let ttl = s
        .env
        .as_contract(&g.address, || s.env.storage().instance().get_ttl());
    assert_eq!(ttl, 500_000);
}

#[test]
fn values_exactly_on_a_limit_are_accepted() {
    let s = setup(3, 14);
    let mut c = config(&s, 2);
    set(&s, 0, BTC_PRICE, NOW + c.max_future_drift);
    set(&s, 1, BTC_PRICE, NOW);
    let edge = BTC_PRICE + BTC_PRICE * c.max_deviation_bps as i128 / 10_000;
    set(&s, 2, edge, NOW);
    assert_eq!(guard(&s, &c).get_price().used, 3);

    let week = 604_800;
    c.sources = Vec::from_array(
        &s.env,
        [0, 1].map(|i| Feed {
            max_age: week,
            ..c.sources.get(i).unwrap()
        }),
    );
    guard(&s, &c); // accepted by the constructor
    c.sources = Vec::from_array(
        &s.env,
        [0, 1].map(|i| Feed {
            max_age: week + 1,
            ..c.sources.get(i).unwrap()
        }),
    );
    assert_rejected(&s, &c);
}
