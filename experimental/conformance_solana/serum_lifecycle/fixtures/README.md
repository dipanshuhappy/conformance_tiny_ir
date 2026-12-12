# serum_lifecycle fixtures

Everything here was read from mainnet-beta (`https://api.mainnet-beta.solana.com`)
with read-only RPC calls. Nothing was ever sent to the chain. The tests read
these files only; they never touch the network.

## `markets/` + `markets.tsv`

`fetch.py` called `getMultipleAccounts` (`encoding: base64`) once, on
2026-12-06 (UTC, the fetching host's clock), at context slot **478308657**.

It asked for 54 pubkeys:

- the 53 entries of `serum_ts_markets.json` with `deprecated: true`
  (30 on `4ckmDgGd…`, 2 on `BJ3jrUzd…`, 21 on `EUqojwWA…`);
- `CTXjuuqLXdddQyzBr1NwBbt3yJMeyn2FxMEZbvSfVohe`, which is not in the listing.
  It is a 388-byte market that the **V1** program (`4ckmDgGd…`) owns.

All 54 accounts exist. `markets/<pubkey>.bin` is the account data, byte for
byte. `markets.tsv` has one row for each account: pubkey, listing name,
listed `programId`, on-chain owner, lamports, data length, slot, and the
sha256 of the data. On every row the on-chain owner equals the listed program.
Every account has `account_flags = 3` (Initialized | Market). No account has
the Disabled bit (128).

| Owner | Length | Count |
|---|---|---|
| `4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn` | 380 | 30 |
| `4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn` | 388 | 1 (CTXjuu…) |
| `BJ3jrUzddfuSrZHXSCxMUUQsjKEyLmuuyZebkcaFp2fg` | 380 | 2 |
| `EUqojwWA2rd19FZrzeBncJsm38Jm1hEhE3zsmX3bRc2o` | 388 | 21 |

## Other files

- `serum_ts_markets.json`: a copy of `/tmp/serum_markets.json` (serum-ts
  `MARKETS`, 99 entries). sha256 `96e6fe1d…cbc959`.
- `serum_dex_v1.so`: the program account data of `4ckmDgGd…` (the ELF).
  It is the same bytes as `solana_litesvm/fixtures/serum_dex_v1.so` and
  `/tmp/dex_v3.so`. sha256 `00ce8e35…ecbc0`.
- `btc_wusdc_v1_latest_tx.json`: `getSignaturesForAddress` (limit 5) on the
  V1 BTC/WUSDC market `CAgAeMD7…` and `getTransaction` of the newest
  signature, from the same day. The newest signature is slot 297150610
  (2024-10-23). It is an Associated Token Account `Create` that uses the
  market as a wallet address. It is **not** a Serum instruction. The next
  signature is slot 74968702 (2021-04-23). This file is evidence only: a
  signature on a market address is not a state transition of the market.
  No test reads it.
