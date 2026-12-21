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
//!
//! `february_2026_*` replays the YieldBlox hack with its on-chain amounts and prices.

// Blend writes 7-decimal fixed-point numbers as 0_7500000 (= 0.75); keep its notation.
#![allow(clippy::zero_prefixed_literal)]

extern crate std;

use guard_oracle::{Asset, GuardOracle, GuardOracleClient};
use mock_oracle::{Asset as MockAsset, MockOracle, MockOracleClient};
use pool_breaker::{BreakerError, Check, Config as BreakerConfig, PoolBreaker, PoolBreakerClient};
use price_guard::{Asset as GuardAsset, Config, Feed, PriceGuard, Source};
use replay_attacker::{Outcome, ReplayAttacker, ReplayAttackerClient};
use soroban_sdk::{
    testutils::{Address as _, BytesN as _, Ledger, MockAuth, MockAuthInvoke},
    token::{StellarAssetClient, TokenClient},
    vec, Address, BytesN, Env, IntoVal, Map, String, Symbol, Vec,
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
    reserve: &pool::ReserveConfig,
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
        p.queue_set_reserve(a, reserve);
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
    let naive_pool = new_pool(
        &env,
        &admin,
        &factory,
        &backstop,
        &mocks[2],
        &[&usdc, &btc],
        &reserve_config(),
    );
    let guarded_pool = new_pool(
        &env,
        &admin,
        &factory,
        &backstop,
        &guarded_oracle,
        &[&usdc, &btc],
        &reserve_config(),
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

// ---------------------------------------------------------------------------
// Replay of the YieldBlox hack, 22 February 2026.
//
// Pool:     CCCCIQSDILITHMM7PBSLVDT5MISSY7R26MNZXCX4H7J5JQ5FPIYOGYFS (mainnet)
// Supply 1: tx b810ba4a8d7547bb024f17b58c32cc644533176206d0f8178d4ba0a545cb7597
// Borrow 1: tx ae721cacee382bdecac8d2c47286ecd42cb4711f658bb2aec7cba60dc64a31ff
// Supply 2: tx 81f304ae627ba294df0f9c0708a58a2fe770b39d65f8cd0efe1d7d6d6cc885a6
// Borrow 2: tx 3e81a3f7b6e17cc22d0a1f33e9dcf90e5664b125b9e61f108b8d2f082f2d4657
//
// Amounts are the raw 7-decimal values from those transactions. Prices are what the pool's
// oracle returned, also at 7 decimals. Sources are listed in docs/YIELDBLOX.md.
//
// Ours, not from the chain: the 0.90 risk factors (the real ones are not published), the pool
// liquidity, and the two honest oracles beside the manipulated one.
// ---------------------------------------------------------------------------
const USTRY_SUPPLY_1: i128 = 130_032_374_199; //        13,003.2374199 USTRY
const USDC_BORROW_1: i128 = 10_001_967_040_837; //   1,000,196.7040837 USDC
const USTRY_SUPPLY_2: i128 = 1_400_000_000_000; //     140,000 USTRY
const XLM_BORROW_2: i128 = 612_492_783_064_502; // 61,249,278.3064502 XLM
const USTRY_HONEST: i128 = 10_574_237; //       $1.0574237
const USTRY_MANIPULATED: i128 = 1_067_372_830; // $106.7372830
const XLM_PRICE: i128 = 1_609_348; //           $0.1609348

struct Replay {
    env: Env,
    mocks: std::vec::Vec<Address>,
    usdc: Address,
    xlm: Address,
    ustry: Address,
    naive_pool: Address,
    guarded_pool: Address,
    guards: Map<Address, Address>,
    backstop: Address,
    admin: Address,
    attacker: Address,
}

impl Replay {
    fn new(factor: u32) -> Self {
        let env = Env::default();
        env.mock_all_auths();
        env.ledger().with_mut(|l| {
            l.timestamp = NOW;
            l.sequence_number = 100;
            l.max_entry_ttl = 3_110_400;
        });
        let admin = Address::generate(&env);
        let token = || {
            env.register_stellar_asset_contract_v2(admin.clone())
                .address()
        };
        let (blnd, usdc, xlm, ustry) = (token(), token(), token(), token());
        let (backstop, factory) = deploy_blend(&env, &admin, &blnd, &usdc);
        env.cost_estimate().budget().reset_unlimited();

        let mocks: std::vec::Vec<Address> = (0..3)
            .map(|_| env.register(MockOracle, (&admin, 7u32)))
            .collect();
        let guarded_oracle = env.register(
            GuardOracle,
            (&admin, 7u32, Asset::Other(Symbol::new(&env, "USD"))),
        );
        let mut guards = Map::new(&env);
        for t in [&usdc, &xlm, &ustry] {
            let mut sources = Vec::new(&env);
            for m in &mocks {
                sources.push_back(Feed {
                    source: Source::Sep40(m.clone(), GuardAsset::Stellar(t.clone())),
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
            let guard = env.register(PriceGuard, (&admin, config));
            GuardOracleClient::new(&env, &guarded_oracle)
                .set_feed(&Asset::Stellar(t.clone()), &guard);
            guards.set(t.clone(), guard);
        }

        let reserve = pool::ReserveConfig {
            c_factor: factor,
            l_factor: factor,
            supply_cap: 1_000_000_000 * ONE,
            ..reserve_config()
        };
        let assets = [&usdc, &xlm, &ustry];
        let deploy = |oracle: &Address| {
            new_pool(&env, &admin, &factory, &backstop, oracle, &assets, &reserve)
        };
        let naive_pool = deploy(&mocks[2]); // trusts the oracle that will be manipulated
        let guarded_pool = deploy(&guarded_oracle);

        let attacker = Address::generate(&env);
        let r = Replay {
            env,
            mocks,
            usdc,
            xlm,
            ustry,
            naive_pool,
            guarded_pool,
            guards,
            backstop,
            admin,
            attacker,
        };
        for i in 0..3 {
            r.price(i, &r.usdc, ONE);
            r.price(i, &r.xlm, XLM_PRICE);
            r.price(i, &r.ustry, USTRY_HONEST);
        }

        // Lenders fill both pools; the attacker holds the USTRY used in the hack, once per pool.
        let lender = Address::generate(&r.env);
        for (t, amount) in [(&r.usdc, 1_500_000 * ONE), (&r.xlm, 110_000_000 * ONE)] {
            StellarAssetClient::new(&r.env, t).mint(&lender, &(2 * amount));
            for p in [&r.naive_pool, &r.guarded_pool] {
                r.submit(p, &lender, SUPPLY, t, amount).unwrap();
            }
        }
        StellarAssetClient::new(&r.env, &r.ustry)
            .mint(&r.attacker, &(2 * (USTRY_SUPPLY_1 + USTRY_SUPPLY_2)));
        r
    }

    fn price(&self, i: usize, token: &Address, raw: i128) {
        MockOracleClient::new(&self.env, &self.mocks[i]).set_price(
            &MockAsset::Stellar(token.clone()),
            &raw,
            &self.env.ledger().timestamp(),
        );
    }

    fn submit(
        &self,
        pool_id: &Address,
        who: &Address,
        kind: u32,
        asset: &Address,
        amount: i128,
    ) -> Result<(), ()> {
        let req = vec![
            &self.env,
            pool::Request {
                request_type: kind,
                address: asset.clone(),
                amount,
            },
        ];
        match pool::Client::new(&self.env, pool_id).try_submit(who, who, who, &req) {
            Ok(Ok(_)) => Ok(()),
            _ => Err(()),
        }
    }

    fn attacker_does(
        &self,
        pool: &Address,
        kind: u32,
        asset: &Address,
        amount: i128,
    ) -> Result<(), ()> {
        self.submit(pool, &self.attacker, kind, asset, amount)
    }

    fn balance(&self, token: &Address) -> i128 {
        TokenClient::new(&self.env, token).balance(&self.attacker)
    }
}

#[test]
fn february_2026_hack_drains_the_single_oracle_pool() {
    let r = Replay::new(0_9000000);
    let p = &r.naive_pool;

    // Control: at the honest price the pool refuses the very same loan.
    r.attacker_does(p, SUPPLY_COLLATERAL, &r.ustry, USTRY_SUPPLY_1)
        .unwrap();
    assert!(r.attacker_does(p, BORROW, &r.usdc, USDC_BORROW_1).is_err());

    r.price(2, &r.ustry, USTRY_MANIPULATED);
    r.attacker_does(p, BORROW, &r.usdc, USDC_BORROW_1).unwrap();
    r.attacker_does(p, SUPPLY_COLLATERAL, &r.ustry, USTRY_SUPPLY_2)
        .unwrap();
    r.attacker_does(p, BORROW, &r.xlm, XLM_BORROW_2).unwrap();

    assert_eq!(r.balance(&r.usdc), USDC_BORROW_1);
    assert_eq!(r.balance(&r.xlm), XLM_BORROW_2);

    // More than $10.8M left the pool against about $162k of real collateral.
    let taken = USDC_BORROW_1 + XLM_BORROW_2 * XLM_PRICE / ONE;
    let collateral = (USTRY_SUPPLY_1 + USTRY_SUPPLY_2) * USTRY_HONEST / ONE;
    assert_eq!(taken / ONE, 10_857_337);
    assert_eq!(collateral / ONE, 161_789);
}

#[test]
fn february_2026_hack_fails_against_the_guarded_pool() {
    let r = Replay::new(0_9000000);
    let p = &r.guarded_pool;
    r.price(2, &r.ustry, USTRY_MANIPULATED);

    r.attacker_does(p, SUPPLY_COLLATERAL, &r.ustry, USTRY_SUPPLY_1)
        .unwrap();
    assert!(r.attacker_does(p, BORROW, &r.usdc, USDC_BORROW_1).is_err());
    r.attacker_does(p, SUPPLY_COLLATERAL, &r.ustry, USTRY_SUPPLY_2)
        .unwrap();
    assert!(r.attacker_does(p, BORROW, &r.xlm, XLM_BORROW_2).is_err());
    assert_eq!(r.balance(&r.usdc), 0);
    assert_eq!(r.balance(&r.xlm), 0);

    // The pool is not frozen: a loan the real collateral supports still goes through.
    r.attacker_does(p, BORROW, &r.usdc, 100_000 * ONE).unwrap();
}

/// The real pool's risk factors are not published, so show the result does not rest on ours:
/// even the most generous setting tried here refuses both loans.
#[test]
fn february_2026_guarded_result_does_not_depend_on_risk_factors() {
    for factor in [0_7500000, 0_9500000, 0_9900000] {
        let r = Replay::new(factor);
        let p = &r.guarded_pool;
        r.price(2, &r.ustry, USTRY_MANIPULATED);
        r.attacker_does(
            p,
            SUPPLY_COLLATERAL,
            &r.ustry,
            USTRY_SUPPLY_1 + USTRY_SUPPLY_2,
        )
        .unwrap();
        assert!(r.attacker_does(p, BORROW, &r.usdc, USDC_BORROW_1).is_err());
        assert!(r.attacker_does(p, BORROW, &r.xlm, XLM_BORROW_2).is_err());
    }
}

/// The testnet replay borrows through a contract, so that refusals are recorded on chain.
/// Same steps, same outcomes, and the refusal is Blend's own "unhealthy position" error.
#[test]
fn replay_attacker_records_what_each_pool_decided() {
    const INVALID_HF: u32 = 1205;
    let r = Replay::new(0_9000000);
    let id = r.env.register(ReplayAttacker, (&r.attacker,));
    let bot = ReplayAttackerClient::new(&r.env, &id);
    TokenClient::new(&r.env, &r.ustry).transfer(&r.attacker, &id, &r.balance(&r.ustry));

    // Sign for `supply` alone: the contract itself must authorise the pool to take its tokens.
    bot.mock_auths(&[MockAuth {
        address: &r.attacker,
        invoke: &MockAuthInvoke {
            contract: &id,
            fn_name: "supply",
            args: (&r.naive_pool, &r.ustry, USTRY_SUPPLY_1).into_val(&r.env),
            sub_invokes: &[],
        },
    }])
    .supply(&r.naive_pool, &r.ustry, &USTRY_SUPPLY_1);
    r.env.mock_all_auths();
    assert_eq!(
        bot.borrow(&r.naive_pool, &r.usdc, &USDC_BORROW_1),
        Outcome::Refused(INVALID_HF),
        "honest price: refused"
    );

    r.price(2, &r.ustry, USTRY_MANIPULATED);
    bot.supply(&r.guarded_pool, &r.ustry, &USTRY_SUPPLY_1);
    for (pool, expected) in [
        (&r.naive_pool, Outcome::Lent),
        (&r.guarded_pool, Outcome::Refused(INVALID_HF)),
    ] {
        assert_eq!(bot.borrow(pool, &r.usdc, &USDC_BORROW_1), expected);
        bot.supply(pool, &r.ustry, &USTRY_SUPPLY_2);
        assert_eq!(bot.borrow(pool, &r.xlm, &XLM_BORROW_2), expected);
    }
    let held = |t: &Address| TokenClient::new(&r.env, t).balance(&id);
    assert_eq!(held(&r.usdc), USDC_BORROW_1);
    assert_eq!(held(&r.xlm), XLM_BORROW_2);
}

// ---------------------------------------------------------------------------
// Pool Breaker: protecting a pool that already exists and is stuck with one oracle.
// ---------------------------------------------------------------------------
const COOLDOWN: u64 = 3_600;
const ACTIVE: u32 = 1;
const ADMIN_ON_ICE: u32 = 2;
const REPAY: u32 = 5;
const WITHDRAW_COLLATERAL: u32 = 3;

/// The single-oracle pool from the replay, with its admin role handed to a breaker.
fn with_breaker(r: &Replay) -> PoolBreakerClient<'_> {
    let id = r.env.register(
        PoolBreaker,
        (BreakerConfig {
            owner: r.admin.clone(),
            pool: r.naive_pool.clone(),
            guards: r.guards.clone(),
            max_deviation_bps: 500,
            cooldown: COOLDOWN,
        },),
    );
    pool::Client::new(&r.env, &r.naive_pool).propose_admin(&id);
    let breaker = PoolBreakerClient::new(&r.env, &id);
    breaker.accept_admin();
    breaker
}

fn all_prices(r: &Replay, ustry_on_pool_oracle: i128) {
    for i in 0..3 {
        r.price(i, &r.usdc, ONE);
        r.price(i, &r.xlm, XLM_PRICE);
        r.price(i, &r.ustry, USTRY_HONEST);
    }
    r.price(2, &r.ustry, ustry_on_pool_oracle);
}

#[test]
fn breaker_stops_the_february_hack_on_an_existing_pool() {
    let r = Replay::new(0_9000000);
    let breaker = with_breaker(&r);
    let pool = pool::Client::new(&r.env, &r.naive_pool);
    r.attacker_does(
        &r.naive_pool,
        SUPPLY_COLLATERAL,
        &r.ustry,
        USTRY_SUPPLY_1 + USTRY_SUPPLY_2,
    )
    .unwrap();
    assert_eq!(breaker.check(&r.ustry), Check::Agrees(0));

    r.price(2, &r.ustry, USTRY_MANIPULATED);
    r.env.set_auths(&[]); // nobody signs anything: anyone can trip
    assert!(matches!(breaker.trip(&r.ustry), Check::Deviates(bps) if bps > 990_000));
    assert_eq!(pool.get_config().status, ADMIN_ON_ICE);

    // The attacker cannot lift the pause, through Blend or through the breaker.
    assert_eq!(pool.update_status(), ADMIN_ON_ICE);
    assert_eq!(
        breaker.try_reset(),
        Err(Ok(BreakerError::CoolingDown.into()))
    );
    r.env.ledger().with_mut(|l| l.timestamp += COOLDOWN);
    r.env.mock_all_auths();
    all_prices(&r, USTRY_MANIPULATED);
    assert_eq!(
        breaker.try_reset(),
        Err(Ok(BreakerError::StillDisagree.into()))
    );

    // The pool still believes $106.74, yet neither loan goes through.
    for (asset, amount) in [(&r.usdc, USDC_BORROW_1), (&r.xlm, XLM_BORROW_2)] {
        assert!(r
            .attacker_does(&r.naive_pool, BORROW, asset, amount)
            .is_err());
        assert_eq!(r.balance(asset), 0);
    }
}

#[test]
fn breaker_leaves_honest_users_free_and_reopens_without_permission() {
    let r = Replay::new(0_9000000);
    let breaker = with_breaker(&r);
    let p = &r.naive_pool;
    r.attacker_does(p, SUPPLY_COLLATERAL, &r.ustry, USTRY_SUPPLY_2)
        .unwrap();
    r.attacker_does(p, BORROW, &r.usdc, 50_000 * ONE).unwrap();

    r.price(2, &r.ustry, USTRY_HONEST * 11 / 10); // 10% off, over the 5% limit
    assert_eq!(breaker.trip(&r.ustry), Check::Deviates(999));
    assert!(r.attacker_does(p, BORROW, &r.usdc, ONE).is_err());
    r.attacker_does(p, REPAY, &r.usdc, 25_000 * ONE).unwrap();
    r.attacker_does(p, WITHDRAW_COLLATERAL, &r.ustry, 10_000 * ONE)
        .unwrap();
    r.attacker_does(p, SUPPLY_COLLATERAL, &r.ustry, 10_000 * ONE)
        .unwrap();

    r.env.ledger().with_mut(|l| l.timestamp += COOLDOWN);
    all_prices(&r, USTRY_HONEST);
    r.env.set_auths(&[]);
    assert_eq!(breaker.reset(), ACTIVE);
    assert!(!breaker.is_tripped());
    r.env.mock_all_auths();
    r.attacker_does(p, BORROW, &r.usdc, ONE).unwrap();
}

#[test]
fn breaker_cannot_be_used_to_harass_a_healthy_pool() {
    let r = Replay::new(0_9000000);
    let breaker = with_breaker(&r);
    let agree = Err(Ok(BreakerError::PricesAgree.into()));

    assert_eq!(breaker.try_trip(&r.ustry), agree);
    r.price(2, &r.ustry, USTRY_HONEST * 104 / 100); // 4% off, inside the 5% limit
    assert_eq!(breaker.try_trip(&r.ustry), agree);
    r.price(0, &r.ustry, USTRY_MANIPULATED); // a source the pool does not use
    r.price(2, &r.ustry, USTRY_HONEST);
    assert_eq!(breaker.try_trip(&r.ustry), agree);
    // Every feed stale: no evidence of a bad price, so no pause.
    r.env.ledger().with_mut(|l| l.timestamp += 7_200);
    assert_eq!(breaker.check(&r.ustry), Check::Unknown);
    assert_eq!(breaker.try_trip(&r.ustry), agree);

    assert_eq!(
        breaker.try_trip(&r.attacker),
        Err(Ok(BreakerError::NotWatched.into()))
    );
    assert_eq!(
        breaker.try_reset(),
        Err(Ok(BreakerError::NotTripped.into()))
    );
}

#[test]
fn breaker_trips_when_the_oracles_cannot_agree_among_themselves() {
    let r = Replay::new(0_9000000);
    let breaker = with_breaker(&r);
    r.price(1, &r.ustry, USTRY_HONEST * 2);
    r.price(2, &r.ustry, USTRY_MANIPULATED);
    assert_eq!(breaker.trip(&r.ustry), Check::SourcesDisagree);
    assert_eq!(
        breaker.try_trip(&r.ustry),
        Err(Ok(BreakerError::AlreadyPaused.into()))
    );
}

#[test]
fn only_the_owner_can_take_the_pool_back() {
    let r = Replay::new(0_9000000);
    let breaker = with_breaker(&r);
    let pool = pool::Client::new(&r.env, &r.naive_pool);
    let release = |signer: &Address| {
        breaker
            .mock_auths(&[MockAuth {
                address: signer,
                invoke: &MockAuthInvoke {
                    contract: &breaker.address,
                    fn_name: "release",
                    args: (&r.admin,).into_val(&r.env),
                    sub_invokes: &[],
                },
            }])
            .try_release(&r.admin)
            .is_ok()
    };
    assert!(!release(&r.attacker));
    assert!(release(&r.admin));
    r.env.mock_all_auths();
    assert_eq!(pool.get_admin(), breaker.address);
    pool.accept_admin();
    assert_eq!(pool.get_admin(), r.admin);
}

/// Self-review finding 1. The owner takes a paused pool back, reopens it, then hands it to the
/// breaker again. The breaker must still be able to pause it.
#[test]
fn breaker_can_trip_again_after_the_owner_took_the_pool_back_and_reopened_it() {
    let r = Replay::new(0_9000000);
    let breaker = with_breaker(&r);
    let pool = pool::Client::new(&r.env, &r.naive_pool);
    r.price(2, &r.ustry, USTRY_MANIPULATED);
    breaker.trip(&r.ustry);

    breaker.release(&r.admin);
    pool.accept_admin();
    pool.set_status(&0);
    pool.propose_admin(&breaker.address);
    breaker.accept_admin();

    breaker.trip(&r.ustry); // the price is still wrong
    assert_eq!(pool.get_config().status, ADMIN_ON_ICE);
    r.attacker_does(&r.naive_pool, SUPPLY_COLLATERAL, &r.ustry, USTRY_SUPPLY_1)
        .unwrap();
    assert!(r
        .attacker_does(&r.naive_pool, BORROW, &r.usdc, USDC_BORROW_1)
        .is_err());
}

/// Self-review finding 1, second path. Blend itself moves a paused pool to frozen when 75% of
/// its backstop is queued for withdrawal, and back to active when the queue empties.
#[test]
fn breaker_can_trip_again_after_blend_froze_and_reopened_the_pool() {
    const FROZEN: u32 = 5;
    let r = Replay::new(0_9000000);
    let breaker = with_breaker(&r);
    let pool = pool::Client::new(&r.env, &r.naive_pool);
    let backstop = backstop::Client::new(&r.env, &r.backstop);
    r.price(2, &r.ustry, USTRY_MANIPULATED);
    breaker.trip(&r.ustry);

    let shares = 40_000 * ONE; // of 50,000
    backstop.queue_withdrawal(&r.admin, &r.naive_pool, &shares);
    assert_eq!(pool.update_status(), FROZEN);
    backstop.dequeue_withdrawal(&r.admin, &r.naive_pool, &shares);
    assert_eq!(pool.update_status(), ACTIVE, "Blend reopened it");

    breaker.trip(&r.ustry);
    assert_eq!(pool.get_config().status, ADMIN_ON_ICE);
}

/// `reset` may only undo the breaker's own pause, never a stricter one set by the pool's admin.
#[test]
fn reset_never_loosens_an_admin_freeze() {
    const ADMIN_FROZEN: u32 = 4;
    let r = Replay::new(0_9000000);
    let breaker = with_breaker(&r);
    let pool = pool::Client::new(&r.env, &r.naive_pool);
    r.price(2, &r.ustry, USTRY_MANIPULATED);
    breaker.trip(&r.ustry);
    breaker.release(&r.admin);
    pool.accept_admin();
    pool.set_status(&ADMIN_FROZEN);
    pool.propose_admin(&breaker.address);
    breaker.accept_admin();

    r.env.ledger().with_mut(|l| l.timestamp += COOLDOWN);
    all_prices(&r, USTRY_HONEST);
    assert_eq!(breaker.reset(), ADMIN_FROZEN);
    assert_eq!(pool.get_config().status, ADMIN_FROZEN);
    assert!(!breaker.is_tripped());
}

#[test]
fn breaker_settings_have_limits() {
    let env = Env::default();
    let accepted = |guards: u32, max_deviation_bps: u32, cooldown: u64| {
        let mut map = Map::new(&env);
        for _ in 0..guards {
            map.set(Address::generate(&env), Address::generate(&env));
        }
        let config = BreakerConfig {
            owner: Address::generate(&env),
            pool: Address::generate(&env),
            guards: map,
            max_deviation_bps,
            cooldown,
        };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            env.register(PoolBreaker, (config,))
        }))
        .is_ok()
    };
    const WEEK: u64 = 604_800;
    assert!(accepted(1, 50, 0) && accepted(16, 5_000, WEEK));
    assert!(!accepted(0, 500, 0), "nothing watched");
    assert!(!accepted(17, 500, 0), "too many to check in one call");
    assert!(!accepted(1, 49, 0), "too tight");
    assert!(!accepted(1, 5_001, 0), "too loose");
    assert!(!accepted(1, 500, WEEK + 1), "paused for too long");
}

/// The limit itself is allowed, a pool price of zero is no evidence, and the breaker reports
/// and keeps itself alive while tripped.
#[test]
fn breaker_boundaries() {
    use soroban_sdk::testutils::storage::Instance as _;
    let r = Replay::new(0_9000000);
    let breaker = with_breaker(&r);
    for i in 0..3 {
        r.price(i, &r.ustry, 10 * ONE);
    }
    r.price(2, &r.ustry, 0);
    assert_eq!(breaker.check(&r.ustry), Check::Unknown);
    r.price(2, &r.ustry, 10 * ONE + ONE / 2); // exactly 5%
    assert_eq!(breaker.check(&r.ustry), Check::Agrees(500));
    r.price(2, &r.ustry, 11 * ONE);
    r.env.ledger().with_mut(|l| l.sequence_number += 450_000);
    breaker.trip(&r.ustry);
    assert!(breaker.is_tripped());
    let ttl = r
        .env
        .as_contract(&breaker.address, || r.env.storage().instance().get_ttl());
    assert_eq!(ttl, 500_000);
}

/// Documents what the breaker cannot do: it is a race.
#[test]
fn known_limit_a_loan_taken_before_the_trip_goes_through() {
    let r = Replay::new(0_9000000);
    let breaker = with_breaker(&r);
    let p = &r.naive_pool;
    r.attacker_does(p, SUPPLY_COLLATERAL, &r.ustry, USTRY_SUPPLY_1)
        .unwrap();
    r.price(2, &r.ustry, USTRY_MANIPULATED);
    r.attacker_does(p, BORROW, &r.usdc, USDC_BORROW_1).unwrap();
    breaker.trip(&r.ustry); // too late for the first loan, in time for the second
    r.attacker_does(p, SUPPLY_COLLATERAL, &r.ustry, USTRY_SUPPLY_2)
        .unwrap();
    assert!(r.attacker_does(p, BORROW, &r.xlm, XLM_BORROW_2).is_err());
}

// ---------------------------------------------------------------------------
// The one-command demo: `./demo.sh`. Every line it prints comes from the contracts' answers.
// ---------------------------------------------------------------------------

/// One pool facing the hack. `before_loans` runs once the price has been manipulated.
fn demo_pool(title: &str, r: &Replay, pool: &Address, before_loans: impl Fn()) -> i128 {
    let id = r.env.register(ReplayAttacker, (&r.attacker,));
    let bot = ReplayAttackerClient::new(&r.env, &id);
    let holding = USTRY_SUPPLY_1 + USTRY_SUPPLY_2;
    TokenClient::new(&r.env, &r.ustry).transfer(&r.attacker, &id, &holding);

    std::println!("\n{title}");
    r.price(2, &r.ustry, USTRY_HONEST);
    bot.supply(pool, &r.ustry, &USTRY_SUPPLY_1);
    let answer = |o: Outcome| match o {
        Outcome::Lent => std::string::String::from("LENT"),
        Outcome::Refused(1205) => "refused (1205: collateral too small)".into(),
        Outcome::Refused(1206) => "refused (1206: borrowing is paused)".into(),
        Outcome::Refused(code) => std::format!("refused ({code})"),
    };
    let loan = |label: &str, token: &Address, amount: i128| {
        let outcome = bot.borrow(pool, token, &amount);
        std::println!("  {label:<36} {}", answer(outcome));
    };
    loan(
        "USTRY $1.06    borrow 1,000,196 USDC",
        &r.usdc,
        USDC_BORROW_1,
    );
    r.price(2, &r.ustry, USTRY_MANIPULATED);
    before_loans();
    loan(
        "USTRY $106.74  borrow 1,000,196 USDC",
        &r.usdc,
        USDC_BORROW_1,
    );
    bot.supply(pool, &r.ustry, &USTRY_SUPPLY_2);
    loan("USTRY $106.74  borrow 61,249,278 XLM", &r.xlm, XLM_BORROW_2);

    let held = |t: &Address| TokenClient::new(&r.env, t).balance(&id);
    let lost = (held(&r.usdc) + held(&r.xlm) * XLM_PRICE / ONE) / ONE;
    std::println!(
        "  Lost by the pool: {}",
        match lost {
            0 => std::string::String::from("$0"),
            l => std::format!("${:.2} million", l as f64 / 1e6),
        }
    );
    lost
}

#[test]
fn demo() {
    std::println!(
        "\nThe YieldBlox hack of 22 February 2026, replayed on Blend's own v2 pool contract."
    );
    std::println!(
        "The attacker owns about $162k of USTRY. One oracle is made to report it at $106.74."
    );

    let r = Replay::new(0_9000000);
    let naive = demo_pool("1. Pool on one oracle", &r, &r.naive_pool, || ());
    let r = Replay::new(0_9000000);
    let guarded = demo_pool("2. New pool on Guard Oracle", &r, &r.guarded_pool, || ());

    let r = Replay::new(0_9000000);
    let breaker = with_breaker(&r);
    let tripped = demo_pool(
        "3. Existing pool on one oracle, with a Pool Breaker as admin",
        &r,
        &r.naive_pool,
        || {
            let check = breaker.trip(&r.ustry);
            let Check::Deviates(bps) = check else {
                panic!("expected a deviation, got {check:?}")
            };
            std::println!(
                "  anyone calls trip(USTRY)             paused: price is {}x the guarded one",
                (bps + 10_000) / 10_000
            );
        },
    );
    std::println!();
    assert_eq!((naive, guarded, tripped), (10_857_337, 0, 0));
}
