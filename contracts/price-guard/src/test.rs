#![cfg(test)]
extern crate std;

use crate::sources::{ProxyReadError, Round};
use crate::*;
use mock_oracle::{Asset as MockAsset, MockOracle, MockOracleClient};
use soroban_sdk::{
    contract, contractimpl, contracttype,
    testutils::{Address as _, Ledger},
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

fn config(s: &Setup, min_sources: u32) -> Config {
    let mut sources = Vec::new(&s.env);
    for id in &s.oracles {
        sources.push_back(Source::Sep40(id.clone(), btc(&s.env)));
    }
    Config {
        sources,
        max_age: 600,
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
    c.sources.set(1, Source::Sep40(seven, btc(&s.env)));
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
    let s = setup(2, 14);
    set(&s, 0, BTC_PRICE, NOW);
    set(&s, 1, BTC_PRICE, NOW);
    let mut c = config(&s, 2);
    // Point a "Chainlink" source at a SEP-40 oracle: wrong interface.
    c.sources.push_back(Source::Chainlink(
        s.oracles[0].clone(),
        BytesN::from_array(&s.env, &[1; 32]),
    ));
    // Point a "RedStone" source at an address with no contract at all.
    c.sources
        .push_back(Source::RedStoneFeed(Address::generate(&s.env)));
    let g = guard(&s, &c);
    let r = g.report();
    assert_eq!(r.verdict, Verdict::Accepted);
    assert_eq!(r.sources.get(2).unwrap().status, Status::Unavailable);
    assert_eq!(r.sources.get(3).unwrap().status, Status::Unavailable);
}

// ---------------------------------------------------------------- other oracle families

#[test]
fn reads_redstone_and_chainlink_formats() {
    let s = setup(1, 14);
    set(&s, 0, BTC_PRICE, NOW - 5);

    let rs = s.env.register(FakeRedStone, ());
    FakeRedStoneClient::new(&s.env, &rs).set(&(100_010u128 * 100_000_000), &((NOW - 2) * 1000)); // 8 dec, ms

    let cl = s.env.register(FakeChainlink, ());
    let feed = BytesN::from_array(&s.env, &[7; 32]);
    let e18: i128 = 1_000_000_000_000_000_000;
    FakeChainlinkClient::new(&s.env, &cl).set(&feed, &(99_990 * e18), &(NOW - 1));

    let mut c = config(&s, 3);
    c.sources.push_back(Source::RedStoneFeed(rs));
    c.sources.push_back(Source::Chainlink(cl, feed));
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
    c.sources
        .push_back(Source::Chainlink(cl, BytesN::from_array(&s.env, &[9; 32])));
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
    c.max_deviation_bps = 10_001;
    bad.push(c);
    let mut c = base.clone();
    c.decimals = 19;
    bad.push(c);
    let mut c = base.clone();
    c.max_age = 0;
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
