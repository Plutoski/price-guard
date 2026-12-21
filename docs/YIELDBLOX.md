# Replaying the YieldBlox hack

On 22 February 2026 an attacker borrowed about $10.86M from the YieldBlox DAO pool on Blend v2, valued at the pool's own oracle prices. (Published loss estimates range from about $10.2M upwards.) [`contracts/guard-oracle/tests/blend.rs`](../contracts/guard-oracle/tests/blend.rs) replays its two loans against two pools that run the unmodified Blend v2 pool contract. The pools are identical except for their oracle. A third pool, on testnet, keeps the single oracle but has a [Pool Breaker](../README.md#a-breaker-for-pools-that-already-exist) as its admin.

```bash
cargo test -p guard-oracle --test blend february_2026
```

| Step | Amount | Pool on one oracle | Pool on Guard Oracle |
|---|---|---|---|
| Oracle reports USTRY at $106.7372830 instead of $1.0574237 | | believes it | votes it out |
| [Supply 1](https://stellar.expert/explorer/public/tx/b810ba4a8d7547bb024f17b58c32cc644533176206d0f8178d4ba0a545cb7597) | 13,003.2374199 USTRY | accepted | accepted |
| [Borrow 1](https://stellar.expert/explorer/public/tx/ae721cacee382bdecac8d2c47286ecd42cb4711f658bb2aec7cba60dc64a31ff) | 1,000,196.7040837 USDC | **lent** | refused |
| [Supply 2](https://stellar.expert/explorer/public/tx/81f304ae627ba294df0f9c0708a58a2fe770b39d65f8cd0efe1d7d6d6cc885a6) | 140,000 USTRY | accepted | accepted |
| [Borrow 2](https://stellar.expert/explorer/public/tx/3e81a3f7b6e17cc22d0a1f33e9dcf90e5664b125b9e61f108b8d2f082f2d4657) | 61,249,278.3064502 XLM | **lent** | refused |
| Result | | $10,857,337 gone against $161,789 of real collateral | nothing lost; a $100,000 loan the collateral supports still works |

Before the price is manipulated, the single-oracle pool refuses the first loan too. The price is the only thing that changes.

## On testnet

[`scripts/replay-yieldblox.sh`](../scripts/replay-yieldblox.sh) sends the same steps to Stellar testnet:

- It deploys Blend v2 from the same unmodified files. The pool, factory, backstop and emitter files have the hashes Blend lists for its [own testnet deployment](https://github.com/blend-capital/blend-utils/blob/main/testnet.contracts.json).
- A refused call normally never becomes a transaction. The borrower is therefore a small contract, [`replay-attacker`](../contracts/replay-attacker/src/lib.rs), that publishes each answer as an event: `Lent`, or `Refused` with Blend's error code. Code 1205 means the collateral does not support the loan.
- The tokens are worthless test tokens (`TUSDC`, `TXLM`, `TUSTRY`, `TBLND`) and the three oracles are mocks.
- The script fails unless every step has the outcome in the table above.

Run on 2026-12-21 23:22 UTC. Full output: [`deployments/yieldblox-replay.json`](../deployments/yieldblox-replay.json).

| Step, in order | One oracle [`CCIO7F…D34V`](https://stellar.expert/explorer/testnet/contract/CCIO7FEDUL43GEQKECDXPDCJUCTFNK3TUI2OMANU3UW7GT7JES4TD34V) | Guard Oracle [`CA6BRS…6IKD`](https://stellar.expert/explorer/testnet/contract/CA6BRSZU66CZ4W6DKMVLDA2T2W2QFJGN2KGWRDNBBKCCBTWZTISP6IKD) | One oracle and breaker [`CDLQKE…EXB6`](https://stellar.expert/explorer/testnet/contract/CDLQKEF7LCQ27MNVTSE6CRTVAUGIYLM67XRXODOQKSAIT5YEFRAPEXB6) |
|---|---|---|---|
| Supply 1 | [Supplied](https://stellar.expert/explorer/testnet/tx/8394aaa401593cf2826635d066f3941b25293d867af03362b4a30781708718d2) | [Supplied](https://stellar.expert/explorer/testnet/tx/79a748b006e9222d6948067ae118bdeb937e15e564e487996227239c8d73ba50) | [Supplied](https://stellar.expert/explorer/testnet/tx/89d504a248e0cfb629887cd91643217905362cf7bcc06ccb68553d15119c54b2) |
| Control: borrow 1 at the honest price | [Refused, code 1205](https://stellar.expert/explorer/testnet/tx/7bd6c112b2589a0cb16f5743b15da61917d81302671df1e5dbb3c31f54b206e9) | [Refused, code 1205](https://stellar.expert/explorer/testnet/tx/cd03dc86f48af6dfb96d2ab8c6731d2df0bf9d29f4d5768873f9acf461313717) | not run |
| [Third oracle reports $106.7372830](https://stellar.expert/explorer/testnet/tx/7075df8d80ed23b7d6ec073d8143e40fb22d3df183aef9d4aade2b177c7b5487) | | | |
| Trip the breaker | | | [Tripped](https://stellar.expert/explorer/testnet/tx/3178689a9bd4430272bf597c313ad0074b744d2819bf7fc8c1f4340597edb42a): price 999,408 bps away |
| Borrow 1 | [Lent](https://stellar.expert/explorer/testnet/tx/429cc43a9bac5f5abeb6f2fb4bcecfea1c6832afd8973b30520f8c2585a3085a) | [Refused, code 1205](https://stellar.expert/explorer/testnet/tx/0108e23ea3e6a6e31c2b8daaaffbeab24a7c3fa49d6f2ea39bb9da2f6f5fcfab) | [Refused, code 1206](https://stellar.expert/explorer/testnet/tx/802b8f838220b8c16b5e4c9d69b332702af4a9986b8c2a54f0db32998bffa109) |
| Supply 2 | [Supplied](https://stellar.expert/explorer/testnet/tx/83d138bfe256d853db0ebc5dc241147177745db86e3b952e5b1810acd89af2eb) | [Supplied](https://stellar.expert/explorer/testnet/tx/f9da70dcfe828a9596aab8d37673a3d4dba175e36e2db890cd56f7c2987aa2ec) | [Supplied](https://stellar.expert/explorer/testnet/tx/151482e7e110b91903f7f98fbb7206151bc989e57e02122c7c7014a4ba905e5a) |
| Borrow 2 | [Lent](https://stellar.expert/explorer/testnet/tx/8245d9e2b80de2447dee4852ee653ee892559aa3ac6cbcc8ba8e222d77038e8a) | [Refused, code 1205](https://stellar.expert/explorer/testnet/tx/d671777ae226aad859bb93aada6c379282d75188c236f97d8b263e9c076af3cd) | [Refused, code 1206](https://stellar.expert/explorer/testnet/tx/4038198f070226fef1d928f5354bacf54e3d0e63425b80369ab9b38602ee1d5e) |
| [Third oracle reports $1.0574237 again](https://stellar.expert/explorer/testnet/tx/9426ffc47ad86899e4e600e8a59164de3d283079f30eedeaf67930fcde83092c), then reset | | | [Reopened](https://stellar.expert/explorer/testnet/tx/2c2b05a625a17e2026c406a68dc510026300a823e2882afbb0726135be5db44b), pool status 1 (active) |
| Honest loan, 100,000 USDC | not run | [Lent](https://stellar.expert/explorer/testnet/tx/61006f23888247014a5fcbf7919b7767c968c12183fcaf2a814a5c495dbafc9c) | [Lent](https://stellar.expert/explorer/testnet/tx/e2b763a60cb55db3c703a2ba08b432c6b012e541339871499f145ab42d24c62e) |
| USDC left of 1,500,000 | 499,803 | 1,400,000 | 1,400,000 |
| XLM left of 110,000,000 | 48,750,722 | 110,000,000 | 110,000,000 |

The pools were attacked one after the other. The 100,000 USDC missing from the second and third pools is the honest loan. Code 1206 means borrowing is paused.

A second account created by the script, with no role in the pool or the breaker, `GAC2XY…ZJRL`, tripped and reset [`CBAFTD…TR4G`](https://stellar.expert/explorer/testnet/contract/CBAFTDLSNWKR2CGUTTBHYHPCX4SRCYOOVY3IUUOJ4U6QW6RWHP47TR4G). We tripped it before the attacker borrowed; a loan taken first would have gone through. The cooldown was 60 seconds so the script could show the reset; a real pool should use longer.

To read a refusal on stellar.expert, click the double arrow beside `borrow(…)`. The transaction status is "Successful" because the attempt was recorded; the pool's answer is in the `loan_attempt` event. In [the refused XLM loan](https://stellar.expert/explorer/testnet/tx/d671777ae226aad859bb93aada6c379282d75188c236f97d8b263e9c076af3cd):

1. The third oracle's `lastprice` for USTRY returns `1067372830`, which is $106.7372830.
2. The USTRY guard's `get_price` returns `10574237` ($1.0574237) with `used: 2`: the third oracle was voted out.
3. The pool's `submit` fails with error 1205, and the event says `Refused, 1205`.

**The demo video shows an earlier run,** from 21:08 UTC the same day, before the fixes in [SECURITY.md](SECURITY.md). Every step had the same outcome. The transactions on screen are [the XLM loan, lent](https://stellar.expert/explorer/testnet/tx/ec60c47dddddaf7b9f20c6b676917beb5bb05f9fdc14c2b024dc2674c8cd62f4), [the same loan, refused](https://stellar.expert/explorer/testnet/tx/68ac75ad6334293545da0ccef45b1d51ec653399cc35b937cc2bb06ac81faa99) and [the breaker being tripped](https://stellar.expert/explorer/testnet/tx/465822e32be6982c238a150278764250bda77030b1114c197061387798b7a725). Full output: [`deployments/video`](../deployments/video).

## Where the numbers come from

- **Supplies:** read from the two mainnet transactions above.
- **Borrows and oracle values:** the raw figures published in two independent analyses, [YieldBlox-10M-PoC](https://github.com/DK27ss/YieldBlox-10M-PoC) and [blnd-huntr](https://github.com/saariuslystoned/blnd-huntr). [Blockaid](https://blockaid.io/blog/73-quarantined-how-blockaid-and-stellar-validators-contained-a-10m-price-manipulation-attack) reports the same borrow totals.
- **Cause and transaction list:** [BlockSec](https://blocksec.com/blog/yieldblox-dao-incident-on-stellar-oracle-misconfiguration-enabled-a-10m-drain).

## What is ours

- **Risk factors.** We found no published record of the pool's factors on that day, so the replay uses 0.90 for every asset. A third test shows the guarded pool refuses both loans at 0.75, 0.95 and 0.99 as well.
- **Pool liquidity.** 1.5M USDC and 110M XLM, enough to cover both loans.
- **Two honest oracles.** The replay gives USTRY three price sources and manipulates one. We have not established that USTRY had three independent feeds on Stellar that day. If it did not, Price Guard could not have been set up for it: a guard needs at least two sources, and with exactly two, a disagreement means no price and no loan.
- **Simplified:** the attacker's earlier debt of about 14,000 USDC and the later liquidations are left out.

So the replay does not show that the hack would have been impossible. It shows that a Blend pool whose oracle needs independent sources to agree refuses these exact loans.
