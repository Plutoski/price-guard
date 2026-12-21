//! # Lending demo
//!
//! A deliberately tiny consumer of the Price Guard. It answers one question:
//! "How many dollars can I borrow against this much BTC?"
//!
//! * It never moves tokens. It only computes a limit and records the decision.
//! * Every decision is emitted as an event, so each scenario leaves a
//!   transaction hash a judge can open on stellar.expert.
//! * If the guard refuses, the demo refuses too, with the guard's reason code.
#![no_std]

use soroban_sdk::{
    contract, contractclient, contracterror, contractevent, contractimpl, contracttype, Address,
    Env,
};

/// Mirror of `price_guard::GuardedPrice` (same field names => same on-chain encoding).
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuardedPrice {
    pub price: i128,
    pub decimals: u32,
    pub timestamp: u64,
    pub used: u32,
    pub spread_bps: u32,
}

/// Mirror of `price_guard::GuardError`.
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

/// Collateral and loan amounts use 7 decimals (like Stellar assets).
pub const AMOUNT_DECIMALS: u32 = 7;

/// Refusal reason codes (match `price_guard::GuardError`, plus 100+ for local errors).
pub const REFUSED_NOT_ENOUGH_FRESH: u32 = 2;
pub const REFUSED_DISAGREE: u32 = 3;
pub const REFUSED_GUARD_UNREACHABLE: u32 = 100;
pub const REFUSED_MATH: u32 = 101;

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Approval {
    /// Guarded BTC/USD price (guard decimals).
    pub price: i128,
    pub price_decimals: u32,
    /// Max loan in USD, 7 decimals.
    pub max_borrow: i128,
    /// How many oracles agreed.
    pub sources_used: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Decision {
    Approved(Approval),
    Refused(u32),
}

#[contractevent(topics = ["quote_approved"])]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuoteApproved {
    #[topic]
    pub borrower: Address,
    pub collateral: i128,
    pub price: i128,
    pub max_borrow: i128,
    pub sources_used: u32,
}

#[contractevent(topics = ["quote_refused"])]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuoteRefused {
    #[topic]
    pub borrower: Address,
    pub collateral: i128,
    pub reason: u32,
}

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum DemoError {
    BadCollateral = 1,
}

#[contracttype]
enum Key {
    Guard,
    LtvBps,
    Last(Address),
}

#[contract]
pub struct LendingDemo;

#[contractimpl]
impl LendingDemo {
    /// `ltv_bps`: loan-to-value, e.g. 5000 = borrow up to 50% of collateral value.
    pub fn __constructor(env: Env, guard: Address, ltv_bps: u32) {
        assert!(ltv_bps > 0 && ltv_bps <= 10_000, "ltv out of range");
        env.storage().instance().set(&Key::Guard, &guard);
        env.storage().instance().set(&Key::LtvBps, &ltv_bps);
        env.storage().instance().extend_ttl(100_000, 500_000);
    }

    /// Ask for a borrow limit against `collateral` BTC (7 decimals).
    /// Records and emits the decision; never reverts on a guard refusal.
    pub fn quote(env: Env, borrower: Address, collateral: i128) -> Result<Decision, DemoError> {
        borrower.require_auth();
        if collateral <= 0 {
            return Err(DemoError::BadCollateral);
        }
        let guard: Address = env.storage().instance().get(&Key::Guard).unwrap();
        let ltv: u32 = env.storage().instance().get(&Key::LtvBps).unwrap();

        let decision = match GuardClient::new(&env, &guard).try_get_price() {
            Ok(Ok(p)) => match max_borrow(collateral, &p, ltv) {
                Some(max) => Decision::Approved(Approval {
                    price: p.price,
                    price_decimals: p.decimals,
                    max_borrow: max,
                    sources_used: p.used,
                }),
                None => Decision::Refused(REFUSED_MATH),
            },
            Err(Ok(GuardError::NotEnoughFreshSources)) => {
                Decision::Refused(REFUSED_NOT_ENOUGH_FRESH)
            }
            Err(Ok(GuardError::SourcesDisagree)) => Decision::Refused(REFUSED_DISAGREE),
            _ => Decision::Refused(REFUSED_GUARD_UNREACHABLE),
        };

        match &decision {
            Decision::Approved(a) => QuoteApproved {
                borrower: borrower.clone(),
                collateral,
                price: a.price,
                max_borrow: a.max_borrow,
                sources_used: a.sources_used,
            }
            .publish(&env),
            Decision::Refused(code) => QuoteRefused {
                borrower: borrower.clone(),
                collateral,
                reason: *code,
            }
            .publish(&env),
        }

        env.storage()
            .persistent()
            .set(&Key::Last(borrower), &decision);
        Ok(decision)
    }

    /// Last decision recorded for `borrower`.
    pub fn last(env: Env, borrower: Address) -> Option<Decision> {
        env.storage().persistent().get(&Key::Last(borrower))
    }

    pub fn guard(env: Env) -> Address {
        env.storage().instance().get(&Key::Guard).unwrap()
    }
}

/// collateral (7 dec BTC) * price (p.decimals USD/BTC) * ltv  ->  USD (7 dec)
fn max_borrow(collateral: i128, p: &GuardedPrice, ltv_bps: u32) -> Option<i128> {
    let value = collateral
        .checked_mul(p.price)?
        .checked_div(10i128.checked_pow(p.decimals)?)?;
    value.checked_mul(ltv_bps as i128)?.checked_div(10_000)
}

#[cfg(test)]
mod test;
