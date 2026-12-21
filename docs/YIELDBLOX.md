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

Run on 2026-12-21 21:08 UTC. Full output: [`deployments/yieldblox-replay.json`](../deployments/yieldblox-replay.json).

| Step, in order | One oracle [`CATM5L…ITLB`](https://stellar.expert/explorer/testnet/contract/CATM5LL6TTAEX547HGMG4THMVVS5SJJKOK2ZR53CPKXVS2I6Z2PXITLB) | Guard Oracle [`CBJDY3…AM5X`](https://stellar.expert/explorer/testnet/contract/CBJDY3TEGRA4AASAJGBPGOLWTDR4UAJRCKKLFZMCIWXYHN3L6LC5AM5X) | One oracle and breaker [`CASOXY…GNAE`](https://stellar.expert/explorer/testnet/contract/CASOXYDPRJGMJTHLIOV2X2A3CRYGHHTFXJ24GYXF4HP725A6OF4SGNAE) |
|---|---|---|---|
| Supply 1 | [Supplied](https://stellar.expert/explorer/testnet/tx/f94ad3c05de32fc6466f8d61dc194a045d7b78b265cdac7319b2708ad335b225) | [Supplied](https://stellar.expert/explorer/testnet/tx/3464d662704fd45fc2807c3f643aba7fb0ac4c5b004a7897074baccaa988f537) | [Supplied](https://stellar.expert/explorer/testnet/tx/8c3b40680ca67dc795cfdee2b20ea33f9b3b94aef16d4bfc524ed7b8e8086d70) |
| Control: borrow 1 at the honest price | [Refused, code 1205](https://stellar.expert/explorer/testnet/tx/ab1ca7f62260a7695211e4caf32e4fa2928e0c313ef6399327980a3b24fb6356) | [Refused, code 1205](https://stellar.expert/explorer/testnet/tx/786b677311d40b3f69821706613f5049657a933f2bf3f50f3b62abacf638fad3) | not run |
| [Third oracle reports $106.7372830](https://stellar.expert/explorer/testnet/tx/dc157cc102fe0365daf9fcaf54995fa56f49f7322de90cf1a393c15a88cfe5f6) | | | |
| Trip the breaker | | | [Tripped](https://stellar.expert/explorer/testnet/tx/465822e32be6982c238a150278764250bda77030b1114c197061387798b7a725): price 999,408 bps away |
| Borrow 1 | [Lent](https://stellar.expert/explorer/testnet/tx/9c753818d9686f024a4635e644ed4c0bdd50a32617d277606fda55c23baa5f49) | [Refused, code 1205](https://stellar.expert/explorer/testnet/tx/05c4dc3856f9ccba5885015d7fc4302ee6ae6614b15d5ce687bec82b693c542d) | [Refused, code 1206](https://stellar.expert/explorer/testnet/tx/5f70ebe7b1c1610f96cfc0cd33fce0a3acba2b4906e77bc6c1c15908ce80fa74) |
| Supply 2 | [Supplied](https://stellar.expert/explorer/testnet/tx/5de498d052cb4108d8d48314dbeb1cb7dd65ff48cd8798f6c5b56ebc505a36aa) | [Supplied](https://stellar.expert/explorer/testnet/tx/c52811b6b16e90aa5fffcc92f6b32c57570e32352fc675005410a51bc8f78b61) | [Supplied](https://stellar.expert/explorer/testnet/tx/8dd039e96e9590f910a7583b03c5aec242eb4ad6d70085e410684672a32856bb) |
| Borrow 2 | [Lent](https://stellar.expert/explorer/testnet/tx/ec60c47dddddaf7b9f20c6b676917beb5bb05f9fdc14c2b024dc2674c8cd62f4) | [Refused, code 1205](https://stellar.expert/explorer/testnet/tx/68ac75ad6334293545da0ccef45b1d51ec653399cc35b937cc2bb06ac81faa99) | [Refused, code 1206](https://stellar.expert/explorer/testnet/tx/94402756137aa9f473df7722326130ebad3fdb83b6ecd5ac37a3ab028f5505a8) |
| [Third oracle reports $1.0574237 again](https://stellar.expert/explorer/testnet/tx/a0bbe86b1742af15a28c79b3c82499b26b513eb206cae3374148566a9d98007a), then reset | | | [Reopened](https://stellar.expert/explorer/testnet/tx/fb0c41fe83aae3eae8735efafd4c2a900c8634c81cd3d8c9067b83bc68a5e1ac), pool status 1 (active) |
| Honest loan, 100,000 USDC | not run | [Lent](https://stellar.expert/explorer/testnet/tx/799f9c61f01de4be8f39af9be906184d679fa5fdd459e2d4fff81c5fc8dcf39e) | [Lent](https://stellar.expert/explorer/testnet/tx/1223e0bb6dc9fe78e88172eb184e164fbcaa193afc2464cdd793d505f58221b1) |
| USDC left of 1,500,000 | 499,803 | 1,400,000 | 1,400,000 |
| XLM left of 110,000,000 | 48,750,722 | 110,000,000 | 110,000,000 |

The pools were attacked one after the other. The 100,000 USDC missing from the second and third pools is the honest loan. Code 1206 means borrowing is paused.

A second account created by the script, with no role in the pool or the breaker, `GDMI3D…WB6S`, tripped and reset [`CDOQ2Q…ORVY`](https://stellar.expert/explorer/testnet/contract/CDOQ2QC7BTY5MDCO4IQVVCF2PWA3PJSZ77NKSNY6BZHM6SXFSQ72ORVY). We tripped it before the attacker borrowed; a loan taken first would have gone through. The cooldown was 60 seconds so the script could show the reset; a real pool should use longer.

To read a refusal on stellar.expert, click the double arrow beside `borrow(…)`. The transaction status is "Successful" because the attempt was recorded; the pool's answer is in the `loan_attempt` event. In [the refused XLM loan](https://stellar.expert/explorer/testnet/tx/68ac75ad6334293545da0ccef45b1d51ec653399cc35b937cc2bb06ac81faa99):

1. The third oracle's `lastprice` for USTRY returns `1067372830`, which is $106.7372830.
2. The USTRY guard's `get_price` returns `10574237` ($1.0574237) with `used: 2`: the third oracle was voted out.
3. The pool's `submit` fails with error 1205, and the event says `Refused, 1205`.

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
