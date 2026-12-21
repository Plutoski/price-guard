//! # Guard Oracle
//!
//! A SEP-40 price feed whose every answer comes from a Price Guard.
//!
//! Blend pools (and any other SEP-40 consumer) take ONE oracle address and call
//! `lastprice(Asset::Stellar(token))` + `decimals()`. Point that address at this
//! contract and each asset is priced by its own guard: median of several oracles,
//! stale and manipulated feeds dropped. When a guard refuses, `lastprice` returns
//! `None`, so the consumer stops instead of acting on a bad price.
//!
//! The SEP-40 types and trait below mirror `sep-40-oracle` 1.4.0 exactly.
#![no_std]

use soroban_sdk::{
    contract, contractclient, contracterror, contractimpl, contracttype, panic_with_error, Address,
    Env, Map, Vec,
};

pub use soroban_sdk::Symbol;

/// SEP-40 asset identifier.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Asset {
    Stellar(Address),
    Other(Symbol),
}

/// SEP-40 price record.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PriceData {
    pub price: i128,
    pub timestamp: u64,
}

/// Mirror of `price_guard::GuardedPrice` (same field names => same encoding).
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

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum OracleError {
    TooManyFeeds = 10,
    BadDecimals = 11,
}

/// Most assets one oracle can map (a Blend pool has a handful of reserves).
pub const MAX_FEEDS: u32 = 16;

#[contracttype]
enum Key {
    Admin,
    Decimals,
    Base,
    Feeds,
}

#[contract]
pub struct GuardOracle;

#[contractimpl]
impl GuardOracle {
    /// `decimals`: precision of every price returned. Blend pools commonly use 7.
    /// `base`: the quote asset, e.g. `Other("USD")`.
    pub fn __constructor(env: Env, admin: Address, decimals: u32, base: Asset) {
        if decimals > 18 {
            panic_with_error!(&env, OracleError::BadDecimals);
        }
        let s = env.storage().instance();
        s.set(&Key::Admin, &admin);
        s.set(&Key::Decimals, &decimals);
        s.set(&Key::Base, &base);
        s.set(&Key::Feeds, &Map::<Asset, Address>::new(&env));
    }

    /// Admin-only: price `asset` with the Price Guard at `guard`.
    pub fn set_feed(env: Env, asset: Asset, guard: Address) {
        require_admin(&env);
        let mut feeds = feeds(&env);
        if !feeds.contains_key(asset.clone()) && feeds.len() >= MAX_FEEDS {
            panic_with_error!(&env, OracleError::TooManyFeeds);
        }
        feeds.set(asset, guard);
        env.storage().instance().set(&Key::Feeds, &feeds);
        env.storage().instance().extend_ttl(100_000, 500_000);
    }

    /// Admin-only: stop pricing `asset` (lastprice returns None afterwards).
    pub fn remove_feed(env: Env, asset: Asset) {
        require_admin(&env);
        let mut feeds = feeds(&env);
        feeds.remove(asset);
        env.storage().instance().set(&Key::Feeds, &feeds);
    }

    /// The guard pricing `asset`, if any.
    pub fn feed(env: Env, asset: Asset) -> Option<Address> {
        feeds(&env).get(asset)
    }

    // ---------------------------------------------------------------- SEP-40

    pub fn base(env: Env) -> Asset {
        env.storage().instance().get(&Key::Base).unwrap()
    }

    pub fn assets(env: Env) -> Vec<Asset> {
        feeds(&env).keys()
    }

    pub fn decimals(env: Env) -> u32 {
        env.storage().instance().get(&Key::Decimals).unwrap()
    }

    /// Prices are computed on read, at ledger precision.
    pub fn resolution(_env: Env) -> u32 {
        1
    }

    /// The guarded price, or `None` when the asset is unknown or its guard refuses.
    pub fn lastprice(env: Env, asset: Asset) -> Option<PriceData> {
        let guard = feeds(&env).get(asset)?;
        let p = match GuardClient::new(&env, &guard).try_get_price() {
            Ok(Ok(p)) => p,
            _ => return None,
        };
        let price = rescale(p.price, p.decimals, Self::decimals(env.clone()))?;
        (price > 0).then_some(PriceData {
            price,
            timestamp: p.timestamp,
        })
    }

    /// No history is kept: only the current guarded price, and only if its
    /// timestamp is exactly `timestamp`.
    pub fn price(env: Env, asset: Asset, timestamp: u64) -> Option<PriceData> {
        Self::lastprice(env, asset).filter(|p| p.timestamp == timestamp)
    }

    /// No history is kept: at most one record, the current guarded price.
    pub fn prices(env: Env, asset: Asset, records: u32) -> Option<Vec<PriceData>> {
        if records == 0 {
            return None;
        }
        Self::lastprice(env.clone(), asset).map(|p| Vec::from_array(&env, [p]))
    }
}

fn require_admin(env: &Env) {
    let admin: Address = env.storage().instance().get(&Key::Admin).unwrap();
    admin.require_auth();
}

fn feeds(env: &Env) -> Map<Asset, Address> {
    env.storage().instance().get(&Key::Feeds).unwrap()
}

fn rescale(value: i128, from: u32, to: u32) -> Option<i128> {
    if from == to {
        Some(value)
    } else if from < to {
        value.checked_mul(10i128.checked_pow(to - from)?)
    } else {
        Some(value / 10i128.checked_pow(from - to)?)
    }
}

#[cfg(test)]
mod test;
