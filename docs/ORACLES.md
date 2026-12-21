# Oracle sources used on testnet

| Oracle | Interface | Testnet contract | Asset / feed |
|---|---|---|---|
| Reflector (external CEX & DEX) | SEP-40 `lastprice(asset)` | `CCYOZJCOPG34LLQQ7N24YXBM7LL62R7ONMZ3G6WZAAYPB5OYKOMJRN63` | `Other("BTC")` |
| RedStone BTC/USD feed | `read_price_and_timestamp() -> Result<(U256, u64 ms), Error>` + `decimals() -> u64` (u64, not u32) | `CA4ANRUJLWRNEY6JT46LP2O7YM2R7HJWYWWIQUPW3WQEYXTV7GHIPC3L` | BTC/USD |
| Chainlink Data Feeds proxy | `latest_round(data_id, decimals) -> Result<Round, ProxyReadError>` | `CBUF6IADAWPWIDWRTHJNINKXHG2UTIQ6TU2F2HRAXWAI7OT3KJPKK6O4` | BTC/USD feed id `0x01a0b4d920000332000000000000000000000000000000000000000000000000` |

Sources (checked 2026-12-21):
- Stellar docs, oracle providers: https://developers.stellar.org/docs/data/oracles/oracle-providers
- SEP-40: https://github.com/stellar/stellar-protocol/blob/master/ecosystem/sep-0040.md
- Chainlink interface: https://github.com/smartcontractkit/chainlink-stellar (`contracts/common/interfaces/src/data_feeds_proxy.rs`)
- Chainlink feed ids: https://docs.chain.link/data-feeds/price-feeds/addresses?network=stellar&networkType=testnet
- RedStone feed reader: `@redstone-finance/stellar-connector` (`PriceFeedStellarContractAdapter`)

If an adapter's assumed interface is wrong for a deployed contract, the guard marks that
source `Unavailable`; it never turns a failed read into a price.
