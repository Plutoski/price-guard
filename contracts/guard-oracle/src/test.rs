extern crate std;

use crate::{Asset, GuardOracle, GuardOracleClient, PriceData};
use mock_oracle::{Asset as MockAsset, MockOracle, MockOracleClient};
use price_guard::{Asset as GuardAsset, Config, Feed, PriceGuard, Source};
use soroban_sdk::{
    testutils::{Address as _, Ledger},
    Address, Env, Symbol, Vec,
};

// The client Blend and other consumers use: a verbatim copy of `PriceFeedTrait`
// from sep-40-oracle 1.4.0. If this compiles and round-trips, the encoding matches.
mod sep40 {
    use crate::{Asset, PriceData};
    use soroban_sdk::{contractclient, Env, Vec};

    #[allow(dead_code)]
    #[contractclient(name = "PriceFeedClient")]
    pub trait PriceFeedTrait {
        fn base(env: Env) -> Asset;
        fn assets(env: Env) -> Vec<Asset>;
        fn decimals(env: Env) -> u32;
        fn resolution(env: Env) -> u32;
        fn price(env: Env, asset: Asset, timestamp: u64) -> Option<PriceData>;
        fn prices(env: Env, asset: Asset, records: u32) -> Option<Vec<PriceData>>;
        fn lastprice(env: Env, asset: Asset) -> Option<PriceData>;
    }
}

const NOW: u64 = 1_766_000_000;

struct World {
    env: Env,
    admin: Address,
    mocks: std::vec::Vec<Address>,
    oracle: Address,
    token: Address,
}

/// 3 mock oracles (7 decimals) -> 1 Price Guard -> Guard Oracle, keyed by a Stellar token.
fn world() -> World {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = NOW);
    let admin = Address::generate(&env);
    let token = Address::generate(&env);

    let mut mocks = std::vec::Vec::new();
    let mut sources = Vec::new(&env);
    for _ in 0..3 {
        let id = env.register(MockOracle, (&admin, 7u32));
        sources.push_back(Feed {
            source: Source::Sep40(id.clone(), GuardAsset::Stellar(token.clone())),
            max_age: 600,
        });
        mocks.push(id);
    }
    let config = Config {
        sources,
        max_future_drift: 60,
        max_deviation_bps: 200,
        min_sources: 2,
        decimals: 14, // guard precision differs on purpose: the oracle rescales to 7
    };
    let guard = env.register(PriceGuard, (&admin, config));
    let oracle = env.register(
        GuardOracle,
        (&admin, 7u32, Asset::Other(Symbol::new(&env, "USD"))),
    );
    GuardOracleClient::new(&env, &oracle).set_feed(&Asset::Stellar(token.clone()), &guard);
    World {
        env,
        admin,
        mocks,
        oracle,
        token,
    }
}

fn set(w: &World, i: usize, usd: i128, ts: u64) {
    let asset = MockAsset::Stellar(w.token.clone());
    MockOracleClient::new(&w.env, &w.mocks[i]).set_price(&asset, &(usd * 10_000_000), &ts);
}

#[test]
fn speaks_sep40_through_the_client_blend_uses() {
    let w = world();
    for i in 0..3 {
        set(&w, i, 100_000, NOW - 5);
    }
    let feed = sep40::PriceFeedClient::new(&w.env, &w.oracle);
    let asset = Asset::Stellar(w.token.clone());

    assert_eq!(feed.decimals(), 7);
    assert_eq!(feed.base(), Asset::Other(Symbol::new(&w.env, "USD")));
    assert_eq!(feed.assets(), Vec::from_array(&w.env, [asset.clone()]));
    assert_eq!(
        feed.lastprice(&asset),
        Some(PriceData {
            price: 100_000 * 10_000_000,
            timestamp: NOW - 5
        })
    );
    assert_eq!(feed.prices(&asset, &3).unwrap().len(), 1);
    assert_eq!(feed.price(&asset, &(NOW - 5)), feed.lastprice(&asset));
    assert_eq!(feed.price(&asset, &NOW), None, "no history is kept");
}

#[test]
fn a_pumped_feed_does_not_move_the_price() {
    let w = world();
    set(&w, 0, 100_000, NOW);
    set(&w, 1, 100_000, NOW);
    set(&w, 2, 1_000_000, NOW);
    let p = GuardOracleClient::new(&w.env, &w.oracle).lastprice(&Asset::Stellar(w.token.clone()));
    assert_eq!(p.unwrap().price, 100_000 * 10_000_000);
}

#[test]
fn a_refusing_guard_means_no_price() {
    let w = world();
    set(&w, 0, 100_000, NOW);
    set(&w, 1, 100_000, NOW - 7_200);
    set(&w, 2, 100_000, NOW - 7_200);
    let o = GuardOracleClient::new(&w.env, &w.oracle);
    assert_eq!(o.lastprice(&Asset::Stellar(w.token.clone())), None);
    assert_eq!(o.prices(&Asset::Stellar(w.token.clone()), &1), None);
}

#[test]
fn unknown_assets_have_no_price() {
    let w = world();
    let o = GuardOracleClient::new(&w.env, &w.oracle);
    assert_eq!(o.lastprice(&Asset::Other(Symbol::new(&w.env, "ETH"))), None);
    assert_eq!(
        o.lastprice(&Asset::Stellar(Address::generate(&w.env))),
        None
    );
}

#[test]
fn feeds_can_be_removed() {
    let w = world();
    for i in 0..3 {
        set(&w, i, 100_000, NOW);
    }
    let o = GuardOracleClient::new(&w.env, &w.oracle);
    let asset = Asset::Stellar(w.token.clone());
    assert!(o.lastprice(&asset).is_some());
    o.remove_feed(&asset);
    assert_eq!(o.lastprice(&asset), None);
    assert_eq!(o.assets().len(), 0);
}

#[test]
fn only_admin_can_map_feeds() {
    let w = world();
    let o = GuardOracleClient::new(&w.env, &w.oracle);
    w.env.set_auths(&[]);
    let r = o.try_set_feed(&Asset::Other(Symbol::new(&w.env, "ETH")), &w.admin);
    assert!(r.is_err());
}

#[test]
fn freezing_needs_frozen_guards_and_is_permanent() {
    let w = world();
    let o = GuardOracleClient::new(&w.env, &w.oracle);
    let asset = Asset::Stellar(w.token.clone());
    let guard = o.feed(&asset).unwrap();
    let err = |e: crate::OracleError| Err(Ok(soroban_sdk::Error::from_contract_error(e as u32)));

    // An admin could still swap the guard's sources, so the oracle refuses to freeze.
    assert_eq!(o.try_freeze(), err(crate::OracleError::GuardNotFrozen));

    price_guard::PriceGuardClient::new(&w.env, &guard).freeze();
    o.freeze();
    assert!(o.is_frozen());

    let frozen = err(crate::OracleError::FeedsFrozen);
    assert_eq!(o.try_set_feed(&asset, &w.admin), frozen);
    assert_eq!(o.try_remove_feed(&asset), frozen);
    assert_eq!(o.feed(&asset), Some(guard));
}

#[test]
fn an_empty_oracle_cannot_be_frozen() {
    let w = world();
    let o = GuardOracleClient::new(&w.env, &w.oracle);
    o.remove_feed(&Asset::Stellar(w.token.clone()));
    assert!(o.try_freeze().is_err());
}

#[test]
fn limits_and_state_are_reported() {
    use soroban_sdk::testutils::storage::Instance as _;
    let w = world();
    let c = GuardOracleClient::new(&w.env, &w.oracle);
    assert!(!c.is_frozen());
    assert_eq!(c.resolution(), 1);
    let new = |decimals: u32| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let usd = Asset::Other(Symbol::new(&w.env, "USD"));
            w.env.register(GuardOracle, (&w.admin, decimals, usd))
        }))
        .is_ok()
    };
    assert!(new(18) && !new(19));

    let guard = c.feed(&Asset::Stellar(w.token.clone())).unwrap();
    for _ in 1..crate::MAX_FEEDS {
        c.set_feed(&Asset::Stellar(Address::generate(&w.env)), &guard);
    }
    let extra = Asset::Stellar(Address::generate(&w.env));
    assert!(c.try_set_feed(&extra, &guard).is_err(), "map is full");
    c.set_feed(&Asset::Stellar(w.token.clone()), &guard); // remapping still works

    let ttl = w
        .env
        .as_contract(&w.oracle, || w.env.storage().instance().get_ttl());
    assert!(ttl >= 100_000, "{ttl}");
}

#[test]
fn rescale_goes_both_ways() {
    use crate::rescale;
    assert_eq!(rescale(5, 7, 7), Some(5));
    assert_eq!(rescale(12_345, 4, 2), Some(123));
    assert_eq!(rescale(12_345, 2, 4), Some(1_234_500));
    assert_eq!(rescale(i128::MAX, 0, 1), None);
}

/// $0.00000000000001 is a price at 14 decimals and zero at 7. Zero must never leave the oracle.
#[test]
fn a_price_too_small_to_show_is_no_price() {
    let w = world();
    let token = MockAsset::Stellar(w.token.clone());
    let mut sources = Vec::new(&w.env);
    for _ in 0..2 {
        let id = w.env.register(MockOracle, (&w.admin, 14u32));
        MockOracleClient::new(&w.env, &id).set_price(&token, &1, &NOW);
        sources.push_back(Feed {
            source: Source::Sep40(id, GuardAsset::Stellar(w.token.clone())),
            max_age: 600,
        });
    }
    let config = Config {
        sources,
        max_future_drift: 60,
        max_deviation_bps: 200,
        min_sources: 2,
        decimals: 14,
    };
    let guard = w.env.register(PriceGuard, (&w.admin, config));
    let c = GuardOracleClient::new(&w.env, &w.oracle);
    let asset = Asset::Stellar(w.token.clone());
    c.set_feed(&asset, &guard);
    assert_eq!(c.lastprice(&asset), None);
}
