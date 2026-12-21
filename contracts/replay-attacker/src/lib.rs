//! The borrower in the testnet replay of the YieldBlox hack.
//!
//! A refused Soroban call normally leaves nothing on chain: the wallet stops at simulation and
//! no transaction is sent. This contract makes refusals visible. It asks a Blend pool for a loan
//! with `try_invoke_contract`, so the transaction succeeds either way, and publishes an event
//! saying whether the pool lent the money or which error it refused with.
//!
//! Test tooling only. It holds worthless testnet tokens and has no other use.
#![no_std]

use soroban_sdk::{
    auth::{ContractContext, InvokerContractAuthEntry, SubContractInvocation},
    contract, contractevent, contractimpl, contracttype, symbol_short, vec, Address, Env, Error,
    IntoVal, Symbol, Val, Vec,
};

// Blend v2 request types.
const SUPPLY_COLLATERAL: u32 = 2;
const BORROW: u32 = 4;

/// Same shape as Blend v2's `Request`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    pub address: Address,
    pub amount: i128,
    pub request_type: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// The pool paid out the loan.
    Lent,
    /// The pool refused with this contract error code (0 if it failed without one).
    Refused(u32),
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoanAttempt {
    #[topic]
    pub pool: Address,
    #[topic]
    pub asset: Address,
    pub amount: i128,
    pub outcome: Outcome,
}

#[contracttype]
enum Key {
    Admin,
}

#[contract]
pub struct ReplayAttacker;

#[contractimpl]
impl ReplayAttacker {
    pub fn __constructor(env: Env, admin: Address) {
        env.storage().instance().set(&Key::Admin, &admin);
        env.storage().instance().extend_ttl(100_000, 500_000);
    }

    /// Supply this contract's own tokens to `pool` as collateral. Fails if the pool refuses.
    pub fn supply(env: Env, pool: Address, asset: Address, amount: i128) {
        require_admin(&env);
        let me = env.current_contract_address();
        env.authorize_as_current_contract(vec![
            &env,
            InvokerContractAuthEntry::Contract(SubContractInvocation {
                context: ContractContext {
                    contract: asset.clone(),
                    fn_name: symbol_short!("transfer"),
                    args: (me, pool.clone(), amount).into_val(&env),
                },
                sub_invocations: vec![&env],
            }),
        ]);
        let args = submit_args(&env, SUPPLY_COLLATERAL, &asset, amount);
        env.invoke_contract::<Val>(&pool, &symbol_short!("submit"), args);
    }

    /// Ask `pool` for a loan. Never fails because of the pool: the answer is returned and
    /// published as a `loan_attempt` event.
    pub fn borrow(env: Env, pool: Address, asset: Address, amount: i128) -> Outcome {
        require_admin(&env);
        let args = submit_args(&env, BORROW, &asset, amount);
        let submit: Symbol = symbol_short!("submit");
        let outcome = match env.try_invoke_contract::<Val, Error>(&pool, &submit, args) {
            Ok(_) => Outcome::Lent,
            Err(Ok(e)) if e.is_type(soroban_sdk::xdr::ScErrorType::Contract) => {
                Outcome::Refused(e.get_code())
            }
            Err(_) => Outcome::Refused(0),
        };
        LoanAttempt {
            pool,
            asset,
            amount,
            outcome: outcome.clone(),
        }
        .publish(&env);
        outcome
    }
}

fn require_admin(env: &Env) {
    let admin: Address = env.storage().instance().get(&Key::Admin).unwrap();
    admin.require_auth();
}

fn submit_args(env: &Env, request_type: u32, asset: &Address, amount: i128) -> Vec<Val> {
    let me = env.current_contract_address();
    let request = Request {
        address: asset.clone(),
        amount,
        request_type,
    };
    (me.clone(), me.clone(), me, vec![env, request]).into_val(env)
}
