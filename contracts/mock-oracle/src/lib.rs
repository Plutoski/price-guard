//! Mock SEP-40 oracle.
//!
//! This contract exists ONLY to demonstrate attacks against a price consumer:
//! an admin can make it report a stale price, a manipulated price, or nothing.
//! It implements the read side of SEP-40 so the Price Guard treats it exactly
//! like Reflector or RedStone's SEP-40 contract.
#![no_std]

use soroban_sdk::{contract, contractimpl, contracttype, Address, Env, Symbol, Vec};

/// SEP-40 asset identifier.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Asset {
    Stellar(Address),
    Other(Symbol),
}

/// SEP-40 price record. `price` is scaled by `decimals()`, `timestamp` is unix seconds.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PriceData {
    pub price: i128,
    pub timestamp: u64,
}

#[contracttype]
enum Key {
    Admin,
    Decimals,
    Base,
    Price(Asset),
}

#[contract]
pub struct MockOracle;

#[contractimpl]
impl MockOracle {
    pub fn __constructor(env: Env, admin: Address, decimals: u32) {
        env.storage().instance().set(&Key::Admin, &admin);
        env.storage().instance().set(&Key::Decimals, &decimals);
        env.storage()
            .instance()
            .set(&Key::Base, &Asset::Other(Symbol::new(&env, "USD")));
        env.storage().instance().extend_ttl(100_000, 500_000);
    }

    /// Admin-only: set the price the oracle will report for `asset`.
    pub fn set_price(env: Env, asset: Asset, price: i128, timestamp: u64) {
        let admin: Address = env.storage().instance().get(&Key::Admin).unwrap();
        admin.require_auth();
        env.storage()
            .persistent()
            .set(&Key::Price(asset), &PriceData { price, timestamp });
    }

    /// Admin-only: make the oracle report nothing for `asset` (simulates an outage).
    pub fn clear_price(env: Env, asset: Asset) {
        let admin: Address = env.storage().instance().get(&Key::Admin).unwrap();
        admin.require_auth();
        env.storage().persistent().remove(&Key::Price(asset));
    }

    // ---- SEP-40 read interface ----

    pub fn base(env: Env) -> Asset {
        env.storage().instance().get(&Key::Base).unwrap()
    }

    pub fn assets(env: Env) -> Vec<Asset> {
        Vec::new(&env)
    }

    pub fn decimals(env: Env) -> u32 {
        env.storage().instance().get(&Key::Decimals).unwrap()
    }

    pub fn resolution(_env: Env) -> u32 {
        300
    }

    pub fn lastprice(env: Env, asset: Asset) -> Option<PriceData> {
        env.storage().persistent().get(&Key::Price(asset))
    }

    pub fn price(env: Env, asset: Asset, timestamp: u64) -> Option<PriceData> {
        let last: Option<PriceData> = env.storage().persistent().get(&Key::Price(asset));
        last.filter(|p| p.timestamp == timestamp)
    }

    pub fn prices(env: Env, asset: Asset, records: u32) -> Option<Vec<PriceData>> {
        if records == 0 {
            return None;
        }
        let last: Option<PriceData> = env.storage().persistent().get(&Key::Price(asset));
        last.map(|p| Vec::from_array(&env, [p]))
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use soroban_sdk::testutils::Address as _;

    #[test]
    fn set_and_read_price() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let id = env.register(MockOracle, (&admin, 14u32));
        let client = MockOracleClient::new(&env, &id);
        let btc = Asset::Other(Symbol::new(&env, "BTC"));

        assert_eq!(client.lastprice(&btc), None);
        client.set_price(&btc, &10_000_000_000_000_000_000i128, &1_700_000_000u64);
        assert_eq!(
            client.lastprice(&btc),
            Some(PriceData {
                price: 10_000_000_000_000_000_000,
                timestamp: 1_700_000_000
            })
        );
        assert_eq!(client.decimals(), 14);

        client.clear_price(&btc);
        assert_eq!(client.lastprice(&btc), None);
    }

    #[test]
    #[should_panic]
    fn non_admin_cannot_set_price() {
        let env = Env::default();
        let admin = Address::generate(&env);
        let id = env.register(MockOracle, (&admin, 14u32));
        let client = MockOracleClient::new(&env, &id);
        let btc = Asset::Other(Symbol::new(&env, "BTC"));
        // No auth mocked -> require_auth fails.
        client.set_price(&btc, &1i128, &1u64);
    }
}
