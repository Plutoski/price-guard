# Price Guard — build plan

## Problem
Lending and trading contracts on Stellar usually trust ONE oracle. If that oracle goes stale
(stops updating) or gets manipulated, the app will lend against a wrong price.

## What we build
1. **price-guard** (Soroban contract)
   - Reads the same pair (BTC/USD) from up to N sources of three kinds:
     - SEP-40 oracles (Reflector, RedStone SEP-40, any SEP-40)
     - RedStone single-feed contracts (`read_price_and_timestamp`)
     - Chainlink Data Feeds proxy (`latest_round(data_id, decimals)`)
   - Normalises every price to one decimal scale and every timestamp to seconds.
   - Drops sources that are unavailable, stale (older than `max_age`), from the future, or non-positive.
   - Takes the median of the fresh prices; drops any price further than `max_deviation_bps` from it.
   - Refuses (typed error) if fewer than `min_sources` survive.
   - `report()` returns per-source status so a dashboard can show *why*.
2. **mock-oracle** — a SEP-40 oracle we control, used ONLY for the attack demo
   (stale feed, manipulated feed, two colluding feeds).
3. **lending-demo** — a tiny consumer: "how much can I borrow against X BTC?".
   It asks the guard, records Approved/Refused as an on-chain event, and never moves real tokens.

## Proof plan (what judges can verify)
- GitHub Actions builds the WASM, runs all tests, deploys to **testnet**, runs the scenarios,
  and writes `deployments/testnet.json` with contract IDs + transaction hashes.
- Live guard instance wired to real Reflector + RedStone + Chainlink BTC/USD on testnet.
- Demo guard instance wired to 3 mock oracles for the attack scenarios.

## Website (Vercel)
Next.js app that reads the live guard's `report()` from testnet RPC in the browser,
shows each source, the verdict, and links every claim to stellar.expert.

## Honest limits (to state in README)
- Testnet only. Mock oracles are used for attack scenarios (we do not control the real ones).
- Lending demo moves no tokens.
- Source decoding for RedStone/Chainlink is written against their published interfaces; a source
  that fails to decode is treated as "unavailable", never as a price.
