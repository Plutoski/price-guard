//! Price Guard inside a REAL Blend v2 lending pool.
//!
//! Uses the unmodified Blend WASM from blend-contract-sdk 2.25.0 (tests/fixtures/blend).
//! Two identical pools are attacked the same way:
//!
//! * the **naive pool** uses one SEP-40 oracle directly (how a pool is set up today);
//! * the **guarded pool** uses Guard Oracle, i.e. three oracles behind a Price Guard.
//!
//! One oracle is pumped 10x. The naive pool lets the attacker borrow against the fake
//! price; the guarded pool does not. When the feeds go stale, the guarded pool stops
//! lending entirely.

// Blend writes 7-decimal fixed-point numbers as 0_7500000 (= 0.75); keep its notation.
#![allow(clippy::zero_prefixed_literal)]

extern crate std;

use guard_oracle::{Asset, GuardOracle, GuardOracleClient};
use mock_oracle::{Asset as MockAsset, MockOracle, MockOracleClient};
use price_guard::{Asset as GuardAsset, Config, Feed, PriceGuard, Source};
use soroban_sdk::{
    testutils::{Address as _, BytesN as _, Ledger},
    token::{StellarAssetClient, TokenClient},
    vec, Address, BytesN, Env, String, Symbol, Vec,
};

// Generated from Blend's own interface, whose functions take up to 9 arguments.
#[allow(clippy::too_many_arguments)]
mod blend {
    pub mod backstop {
        soroban_sdk::contractimport!(file = "tests/fixtures/blend/backstop.wasm");
    }
    pub mod comet {
        soroban_sdk::contractimport!(file = "tests/fixtures/blend/comet.wasm");
    }
    pub mod emitter {
        soroban_sdk::contractimport!(file = "tests/fixtures/blend/emitter.wasm");
    }
    pub mod pool {
        soroban_sdk::contractimport!(file = "tests/fixtures/blend/pool.wasm");
    }
    pub mod pool_factory {
        soroban_sdk::contractimport!(file = "tests/fixtures/blend/pool_factory.wasm");
    }
}
use blend::{backstop, comet, emitter, pool, pool_factory};

const NOW: u64 = 1_766_000_000;
const ONE: i128 = 10_000_000; // 7 decimals for tokens and prices

// Blend request types (pool contract).
const SUPPLY: u32 = 0;
const SUPPLY_COLLATERAL: u32 = 2;
const BORROW: u32 = 4;

struct World {
    env: Env,
    mocks: std::vec::Vec<Address>,
    usdc: Address,
    btc: Address,
    naive_pool: Address,
    guarded_pool: Address,
    attacker: Address,
}

fn reserve_config() -> pool::ReserveConfig {
    // Same values as blend-contract-sdk's default_reserve_config()
    pool::ReserveConfig {
        decimals: 7,
        c_factor: 0_7500000,
        l_factor: 0_7500000,
        util: 0_7500000,
        max_util: 0_9500000,
        r_base: 0_0100000,
        r_one: 0_0500000,
        r_two: 0_5000000,
        r_three: 1_5000000,
        reactivity: 0_0000020,
        index: 0,
        supply_cap: 100_000_000 * ONE,
        enabled: true,
    }
}

/// Blend protocol deployment, ported from blend-contract-sdk's BlendFixture.
/// Returns (backstop, pool_factory) contract ids.
fn deploy_blend(
    env: &Env,
    deployer: &Address,
    blnd: &Address,
    usdc: &Address,
) -> (Address, Address) {
    env.cost_estimate().budget().reset_unlimited();
    let emitter_id = env.register(emitter::WASM, ());
    let backstop_id = Address::generate(env);
    let factory_id = Address::generate(env);
    let comet_id = env.register(comet::WASM, ());

    StellarAssetClient::new(env, blnd).mint(deployer, &(1_000 * ONE * 2001));
    StellarAssetClient::new(env, usdc).mint(deployer, &(25 * ONE * 2001));

    let comet_client = comet::Client::new(env, &comet_id);
    comet_client.init(
        deployer,
        &vec![env, blnd.clone(), usdc.clone()],
        &vec![env, 0_8000000, 0_2000000],
        &vec![env, 1_000 * ONE, 25 * ONE],
        &0_0030000,
    );
    comet_client.join_pool(
        &(199_900 * ONE),
        &vec![env, 1_000 * ONE * 2000, 25 * ONE * 2000],
        deployer,
    );

    StellarAssetClient::new(env, blnd).set_admin(&emitter_id);
    emitter::Client::new(env, &emitter_id).initialize(blnd, &backstop_id, &comet_id);

    env.register_at(
        &backstop_id,
        backstop::WASM,
        (
            comet_id,
            emitter_id,
            blnd.clone(),
            usdc.clone(),
            factory_id.clone(),
            Vec::<(Address, i128)>::new(env),
        ),
    );
    let pool_hash = env.deployer().upload_contract_wasm(pool::WASM);
    env.register_at(
        &factory_id,
        pool_factory::WASM,
        (pool_factory::PoolInitMeta {
            backstop: backstop_id.clone(),
            blnd_id: blnd.clone(),
            pool_hash,
        },),
    );
    env.cost_estimate().budget().reset_default();
    (backstop_id, factory_id)
}

fn new_pool(
    env: &Env,
    w_admin: &Address,
    factory: &Address,
    backstop: &Address,
    oracle: &Address,
    assets: &[&Address],
) -> Address {
    let id = pool_factory::Client::new(env, factory).deploy(
        w_admin,
        &String::from_str(env, "pool"),
        &BytesN::<32>::random(env),
        oracle,
        &0_1000000,
        &4,
        &ONE,
    );
    let p = pool::Client::new(env, &id);
    for a in assets {
        p.queue_set_reserve(a, &reserve_config());
        p.set_reserve(a);
    }
    backstop::Client::new(env, backstop).deposit(w_admin, &id, &(50_000 * ONE));
    p.set_status(&3);
    p.update_status();
    id
}

fn world() -> World {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| {
        l.timestamp = NOW;
        l.sequence_number = 100;
        l.max_entry_ttl = 3_110_400; // Blend extends entries to ~2.07M ledgers
    });
    let admin = Address::generate(&env);
    let blnd = env
        .register_stellar_asset_contract_v2(admin.clone())
        .address();
    let usdc = env
        .register_stellar_asset_contract_v2(admin.clone())
        .address();
    let btc = env
        .register_stellar_asset_contract_v2(admin.clone())
        .address();
    let (backstop, factory) = deploy_blend(&env, &admin, &blnd, &usdc);

    // Three independent mock oracles pricing both assets.
    let mut mocks = std::vec::Vec::new();
    for _ in 0..3 {
        mocks.push(env.register(MockOracle, (&admin, 7u32)));
    }
    let world_mocks = mocks.clone();

    // Guarded oracle: one Price Guard per asset over the three mocks.
    let guard_for = |token: &Address| {
        let mut sources = Vec::new(&env);
        for m in &mocks {
            sources.push_back(Feed {
                source: Source::Sep40(m.clone(), GuardAsset::Stellar(token.clone())),
                max_age: 600,
            });
        }
        let config = Config {
            sources,
            max_future_drift: 60,
            max_deviation_bps: 200,
            min_sources: 2,
            decimals: 7,
        };
        env.register(PriceGuard, (&admin, config))
    };
    let guarded_oracle = env.register(
        GuardOracle,
        (&admin, 7u32, Asset::Other(Symbol::new(&env, "USD"))),
    );
    let go = GuardOracleClient::new(&env, &guarded_oracle);
    go.set_feed(&Asset::Stellar(usdc.clone()), &guard_for(&usdc));
    go.set_feed(&Asset::Stellar(btc.clone()), &guard_for(&btc));

    env.cost_estimate().budget().reset_unlimited();
    // Naive pool trusts mock #3 alone. Guarded pool trusts Guard Oracle.
    let naive_pool = new_pool(&env, &admin, &factory, &backstop, &mocks[2], &[&usdc, &btc]);
    let guarded_pool = new_pool(
        &env,
        &admin,
        &factory,
        &backstop,
        &guarded_oracle,
        &[&usdc, &btc],
    );

    let attacker = Address::generate(&env);
    let w = World {
        env,
        mocks: world_mocks,
        usdc,
        btc,
        naive_pool,
        guarded_pool,
        attacker,
    };

    // Honest prices on all three oracles: BTC $100,000, USDC $1.
    for i in 0..3 {
        price(&w, i, &w.btc.clone(), 100_000, NOW);
        price(&w, i, &w.usdc.clone(), 1, NOW);
    }

    // A lender fills both pools with 1,000,000 USDC; the attacker holds 1 BTC.
    let lender = Address::generate(&w.env);
    StellarAssetClient::new(&w.env, &w.usdc).mint(&lender, &(2_000_000 * ONE));
    StellarAssetClient::new(&w.env, &w.btc).mint(&w.attacker, &(2 * ONE));
    for p in [&w.naive_pool, &w.guarded_pool] {
        submit(&w, p, &lender, SUPPLY, &w.usdc.clone(), 1_000_000 * ONE).unwrap();
        submit(
            &w,
            p,
            &w.attacker.clone(),
            SUPPLY_COLLATERAL,
            &w.btc.clone(),
            ONE,
        )
        .unwrap();
    }
    w
}

fn price(w: &World, i: usize, token: &Address, usd: i128, ts: u64) {
    MockOracleClient::new(&w.env, &w.mocks[i]).set_price(
        &MockAsset::Stellar(token.clone()),
        &(usd * ONE),
        &ts,
    );
}

fn submit(
    w: &World,
    pool_id: &Address,
    who: &Address,
    kind: u32,
    asset: &Address,
    amount: i128,
) -> Result<(), ()> {
    let req = vec![
        &w.env,
        pool::Request {
            request_type: kind,
            address: asset.clone(),
            amount,
        },
    ];
    match pool::Client::new(&w.env, pool_id).try_submit(who, who, who, &req) {
        Ok(Ok(_)) => Ok(()),
        _ => Err(()),
    }
}

fn usdc_balance(w: &World, who: &Address) -> i128 {
    TokenClient::new(&w.env, &w.usdc).balance(who)
}

// 1 BTC at $100,000 with c_factor 0.75 and l_factor 0.75 => honest borrow limit $56,250.
const HONEST_LOAN: i128 = 50_000 * ONE;
const ATTACK_LOAN: i128 = 300_000 * ONE; // only possible if BTC is believed to be ~$530k+

#[test]
fn both_pools_lend_normally_on_honest_prices() {
    let w = world();
    assert!(submit(&w, &w.naive_pool, &w.attacker, BORROW, &w.usdc, HONEST_LOAN).is_ok());
    assert!(submit(
        &w,
        &w.guarded_pool,
        &w.attacker,
        BORROW,
        &w.usdc,
        HONEST_LOAN
    )
    .is_ok());
    assert!(
        submit(
            &w,
            &w.guarded_pool,
            &w.attacker,
            BORROW,
            &w.usdc,
            ATTACK_LOAN
        )
        .is_err(),
        "over the honest limit"
    );
}

#[test]
fn pumping_one_oracle_drains_the_naive_pool_but_not_the_guarded_one() {
    let w = world();
    price(&w, 2, &w.btc, 1_000_000, NOW); // attacker pumps BTC 10x on one oracle

    let before = usdc_balance(&w, &w.attacker);
    assert!(
        submit(&w, &w.naive_pool, &w.attacker, BORROW, &w.usdc, ATTACK_LOAN).is_ok(),
        "naive pool believes the pumped price"
    );
    assert_eq!(
        usdc_balance(&w, &w.attacker) - before,
        ATTACK_LOAN,
        "attacker walked away with $300k against $100k of BTC"
    );

    assert!(
        submit(
            &w,
            &w.guarded_pool,
            &w.attacker,
            BORROW,
            &w.usdc,
            ATTACK_LOAN
        )
        .is_err(),
        "guarded pool prices BTC at the honest median"
    );
    assert!(
        submit(
            &w,
            &w.guarded_pool,
            &w.attacker,
            BORROW,
            &w.usdc,
            HONEST_LOAN
        )
        .is_ok(),
        "honest borrowing still works"
    );
}

#[test]
fn stale_oracles_stop_the_guarded_pool() {
    let w = world();
    w.env.ledger().with_mut(|l| l.timestamp = NOW + 7_200); // feeds now 2 hours old

    assert!(
        submit(
            &w,
            &w.guarded_pool,
            &w.attacker,
            BORROW,
            &w.usdc,
            HONEST_LOAN
        )
        .is_err(),
        "guard refuses stale prices, so the pool will not lend"
    );
    // Control: the naive pool keeps lending on the same 2-hour-old price.
    assert!(
        submit(&w, &w.naive_pool, &w.attacker, BORROW, &w.usdc, HONEST_LOAN).is_ok(),
        "the pool alone does not notice that its oracle stopped updating"
    );
}
