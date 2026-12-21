//! Adapters for each oracle family. Every adapter returns `Option<Reading>`:
//! `None` means "this source could not be read" (missing contract, wrong interface,
//! no data, overflow). A source that cannot be read is NEVER turned into a price.

use soroban_sdk::{
    contractclient, contracterror, contracttype, Address, BytesN, Env, Symbol, I256, U256,
};

/// SEP-40 asset identifier (Reflector, RedStone SEP-40, any SEP-40 oracle).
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

#[allow(dead_code)]
#[contractclient(name = "Sep40Client")]
pub trait Sep40 {
    fn lastprice(env: Env, asset: Asset) -> Option<PriceData>;
    fn decimals(env: Env) -> u32;
}

/// RedStone single-feed contract (push model), e.g. BTC/USD feed on testnet.
/// Interface as deployed (stellar.expert, testnet CA4ANRUJ…PC3L):
/// `read_price_and_timestamp() -> Result<(U256, u64), Error>` and `decimals() -> u64`.
/// Note `decimals` is u64 here, unlike SEP-40's u32.
#[allow(dead_code)]
#[contractclient(name = "RedStoneFeedClient")]
pub trait RedStoneFeed {
    fn read_price_and_timestamp(env: Env) -> (U256, u64);
    fn decimals(env: Env) -> u64;
}

/// Chainlink Data Feeds proxy round (from smartcontractkit/chainlink-stellar).
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Round {
    pub answer: I256,
    pub round_id: u64,
    pub timestamp: u64,
}

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum ProxyReadError {
    NoDataPresent = 50,
    InvalidDecimals = 51,
    RoundsToZero = 52,
}

#[allow(dead_code)]
#[contractclient(name = "ChainlinkProxyClient")]
pub trait ChainlinkProxy {
    fn latest_round(env: Env, data_id: BytesN<32>, decimals: u32) -> Result<Round, ProxyReadError>;
}

/// Chainlink answers are requested at 18 decimals (the proxy's native precision).
pub const CHAINLINK_DECIMALS: u32 = 18;

/// A configured price source.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Source {
    /// Any SEP-40 oracle: (oracle contract, asset).
    Sep40(Address, Asset),
    /// RedStone per-asset price feed contract.
    RedStoneFeed(Address),
    /// Chainlink Data Feeds proxy: (proxy contract, 32-byte feed id).
    Chainlink(Address, BytesN<32>),
}

impl Source {
    /// The contract this source reads from.
    pub fn contract(&self) -> &Address {
        match self {
            Source::Sep40(oracle, _) => oracle,
            Source::RedStoneFeed(feed) => feed,
            Source::Chainlink(proxy, _) => proxy,
        }
    }
}

/// A raw reading before normalisation.
pub struct Reading {
    pub price: i128,
    pub decimals: u32,
    /// Unix timestamp in seconds (milliseconds are converted).
    pub timestamp: u64,
}

/// Timestamps above this are treated as milliseconds (10^11 seconds is year 5138).
const MS_THRESHOLD: u64 = 100_000_000_000;

pub fn to_seconds(ts: u64) -> u64 {
    if ts > MS_THRESHOLD {
        ts / 1000
    } else {
        ts
    }
}

pub fn read(env: &Env, source: &Source) -> Option<Reading> {
    match source {
        Source::Sep40(oracle, asset) => {
            let client = Sep40Client::new(env, oracle);
            let data = match client.try_lastprice(asset) {
                Ok(Ok(Some(d))) => d,
                _ => return None,
            };
            let decimals = match client.try_decimals() {
                Ok(Ok(d)) => d,
                _ => return None,
            };
            Some(Reading {
                price: data.price,
                decimals,
                timestamp: to_seconds(data.timestamp),
            })
        }
        Source::RedStoneFeed(feed) => {
            let client = RedStoneFeedClient::new(env, feed);
            let (price, ts) = match client.try_read_price_and_timestamp() {
                Ok(Ok(v)) => v,
                _ => return None,
            };
            let decimals: u32 = match client.try_decimals() {
                Ok(Ok(d)) => d.try_into().ok()?,
                _ => return None,
            };
            let price: i128 = price.to_u128()?.try_into().ok()?;
            Some(Reading {
                price,
                decimals,
                timestamp: to_seconds(ts),
            })
        }
        Source::Chainlink(proxy, data_id) => {
            let client = ChainlinkProxyClient::new(env, proxy);
            let round = match client.try_latest_round(data_id, &CHAINLINK_DECIMALS) {
                Ok(Ok(r)) => r,
                _ => return None,
            };
            let price = round.answer.to_i128()?;
            Some(Reading {
                price,
                decimals: CHAINLINK_DECIMALS,
                timestamp: to_seconds(round.timestamp),
            })
        }
    }
}

/// Rescale `value` from `from` decimals to `to` decimals. `None` on overflow.
pub fn rescale(value: i128, from: u32, to: u32) -> Option<i128> {
    if from == to {
        Some(value)
    } else if from < to {
        value.checked_mul(10i128.checked_pow(to - from)?)
    } else {
        Some(value / 10i128.checked_pow(from - to)?)
    }
}
