# Price Guard: notes for people and coding agents

Soroban contracts that stop a lending pool from acting on a stale or manipulated price. Start with [README.md](README.md).

## Run the demo

```bash
./demo.sh
```

Needs Rust stable. No key, account, network node or environment variable. It replays the February 2026 YieldBlox hack against three pools built from Blend's own v2 contracts and prints what each pool answered. The run fails if any outcome changes.

## Check everything

```bash
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test                              # 70 tests
cd web && npm ci && npm run lint && npm test && npm run build
```

Building WASM also needs `rustup target add wasm32v1-none` and the Stellar CLI: `stellar contract build`.

## Where things are

| Path | What |
|---|---|
| `contracts/price-guard` | reads up to N oracles and returns a median, or a typed refusal |
| `contracts/pool-breaker` | circuit breaker that becomes the admin of an existing Blend pool |
| `contracts/guard-oracle` | SEP-40 oracle over Price Guard, for new Blend pools |
| `contracts/guard-oracle/tests/blend.rs` | tests against Blend's unmodified WASM, and the demo |
| `contracts/lending-demo`, `mock-oracle`, `replay-attacker` | demo and test tooling only |
| `deployments/*.json` | testnet contract IDs and transaction hashes, written by the scripts |
| `web/src/lib/simulate.ts` | the contract's rule in TypeScript, for the website's attack panel; `web/tests` checks it against the recorded testnet results |
| `web/src/lib/breaker.ts` | Pool Breaker's `trip` and `reset` rules in TypeScript, for the website's breaker panel; checked the same way |
| `docs/ADOPT.md` | how a pool owner puts a guard on a Blend pool |
| `docs/SECURITY.md` | the self-review: what was found, fixed and accepted |
| `docs/YIELDBLOX.md` | the replay: steps, sources, and which inputs are ours |

## Rules for changes

- A source that cannot be read becomes `Unavailable`. Never turn it into a price.
- Do not edit `contracts/guard-oracle/tests/fixtures/blend/*.wasm`. `SHA256SUMS` must keep matching.
- Do not write a claim in the README that no test or testnet transaction shows. Say what is mocked.
- Testnet only. Not audited.
