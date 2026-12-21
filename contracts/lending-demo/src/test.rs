extern crate std;

use crate::*;
use mock_oracle::{Asset as MockAsset, MockOracle, MockOracleClient};
use price_guard::{Asset, Config, Feed, PriceGuard, Source};
use soroban_sdk::{
    testutils::{Address as _, Events as _, Ledger},
    Address, Env, Symbol, Vec,
};

const NOW: u64 = 1_766_000_000;
const D14: i128 = 100_000_000_000_000;
const ONE_BTC: i128 = 10_000_000; // 7 decimals
const ONE_USD: i128 = 10_000_000;

struct World {
    env: Env,
    oracles: std::vec::Vec<Address>,
    demo: Address,
    borrower: Address,
}

fn world() -> World {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = NOW);
    let admin = Address::generate(&env);

    let mut oracles = std::vec::Vec::new();
    let mut sources = Vec::new(&env);
    for _ in 0..3 {
        let id = env.register(MockOracle, (&admin, 14u32));
        sources.push_back(Feed {
            source: Source::Sep40(id.clone(), Asset::Other(Symbol::new(&env, "BTC"))),
            max_age: 600,
        });
        oracles.push(id);
    }
    let config = Config {
        sources,
        max_future_drift: 60,
        max_deviation_bps: 200,
        min_sources: 2,
        decimals: 14,
    };
    let guard = env.register(PriceGuard, (&admin, config));
    let demo = env.register(LendingDemo, (&guard, 5_000u32)); // 50% LTV
    let borrower = Address::generate(&env);
    World {
        env,
        oracles,
        demo,
        borrower,
    }
}

fn set(w: &World, i: usize, usd: i128, ts: u64) {
    let btc = MockAsset::Other(Symbol::new(&w.env, "BTC"));
    MockOracleClient::new(&w.env, &w.oracles[i]).set_price(&btc, &(usd * D14), &ts);
}

#[test]
fn approves_with_healthy_oracles() {
    let w = world();
    for i in 0..3 {
        set(&w, i, 100_000, NOW);
    }
    let demo = LendingDemoClient::new(&w.env, &w.demo);
    let d = demo.quote(&w.borrower, &ONE_BTC);
    assert_eq!(
        w.env
            .events()
            .all()
            .filter_by_contract(&w.demo)
            .events()
            .len(),
        1,
        "one decision event"
    );
    match d.clone() {
        Decision::Approved(a) => {
            assert_eq!(a.max_borrow, 50_000 * ONE_USD); // 1 BTC * $100k * 50%
            assert_eq!(a.sources_used, 3);
        }
        other => panic!("expected approval, got {:?}", other),
    }
    assert_eq!(demo.last(&w.borrower), Some(d));
}

#[test]
fn refuses_when_oracles_are_stale() {
    let w = world();
    set(&w, 0, 100_000, NOW);
    set(&w, 1, 100_000, NOW - 7_200);
    set(&w, 2, 100_000, NOW - 7_200);
    let demo = LendingDemoClient::new(&w.env, &w.demo);
    assert_eq!(
        demo.quote(&w.borrower, &ONE_BTC),
        Decision::Refused(REFUSED_NOT_ENOUGH_FRESH)
    );
}

#[test]
fn a_pumped_oracle_cannot_inflate_the_loan() {
    let w = world();
    set(&w, 0, 100_000, NOW);
    set(&w, 1, 100_000, NOW);
    set(&w, 2, 1_000_000, NOW); // attacker pumps one feed 10x
    let demo = LendingDemoClient::new(&w.env, &w.demo);
    match demo.quote(&w.borrower, &ONE_BTC) {
        Decision::Approved(a) => {
            assert_eq!(a.max_borrow, 50_000 * ONE_USD, "loan unchanged by the pump")
        }
        other => panic!("expected approval at honest price, got {:?}", other),
    }
}

#[test]
fn refuses_when_remaining_oracles_disagree() {
    let w = world();
    set(&w, 0, 100_000, NOW);
    set(&w, 1, 120_000, NOW);
    // oracle 2 is down (never set)
    let demo = LendingDemoClient::new(&w.env, &w.demo);
    assert_eq!(
        demo.quote(&w.borrower, &ONE_BTC),
        Decision::Refused(REFUSED_DISAGREE)
    );
}

#[test]
fn refuses_when_guard_is_unreachable() {
    let env = Env::default();
    env.mock_all_auths();
    let not_a_guard = Address::generate(&env);
    let demo_id = env.register(LendingDemo, (&not_a_guard, 5_000u32));
    let demo = LendingDemoClient::new(&env, &demo_id);
    let borrower = Address::generate(&env);
    assert_eq!(
        demo.quote(&borrower, &ONE_BTC),
        Decision::Refused(REFUSED_GUARD_UNREACHABLE)
    );
}

#[test]
fn rejects_non_positive_collateral() {
    let w = world();
    let demo = LendingDemoClient::new(&w.env, &w.demo);
    assert_eq!(
        demo.try_quote(&w.borrower, &0),
        Err(Ok(DemoError::BadCollateral))
    );
}
