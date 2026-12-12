# serum_numeric fixtures

## `v1_markets.json` / `v1_markets.bin`

Every 380-byte account owned by the deprecated Serum DEX v1 program
`4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn`, fetched read-only from
`https://api.mainnet-beta.solana.com`:

```json
{"method":"getProgramAccounts","params":["4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn",
  {"encoding":"base64","filters":[{"dataSize":380}],"withContext":true}]}
```

- Fetch date: 2026-12-06 (UTC, the fetching host's clock); context slot
  478309594, `apiVersion` 4.3.0-beta.2.
- 45 accounts: 42 initialized markets (`account_flags` = 3) and 3 zeroed
  accounts (flags 0, lot sizes 0 — never initialized).
- `v1_markets.json` is the RPC response, unchanged. `v1_markets.bin` is
  the same data, re-encoded for the tests: 45 records of 412 bytes, in the
  response's order — the account pubkey (32 bytes), then its 380 data bytes.
  The tests check every initialized record's `own_address` (bytes 13..45)
  equals its pubkey.
- BTC/USDT `8AcVjMG2LTbpkjNoyq8RwysokqZunkjy3d5JDzxC6BJa` is in this set;
  its vaults are `serum_demo/fixtures/btc_usdt_{coin,pc}_vault.bin`
  (fetched 2026-12-06, slots 478244671–478244672), reused by path.

```text
55a3560c0fce355aca8a9df4edd303098a48749e41eddb7b891cd790e76f44c3  v1_markets.json
f9732f234e3f92e477aaf304b8d58d7bf6bd6ff86b616d102b22ad70dc9250d7  v1_markets.bin
```

Nothing here is written by hand. The tests read these files only; they never
touch the network.

## The program

The ELF is `solana_litesvm/fixtures/serum_dex_v1.so` (sha256
`00ce8e35717395cdf14a53c18dfde3b54cb2827b536dd86bf0427f59628ecbc0`,
byte-identical to `/tmp/dex_v3.so`), reused by path. Its instruction
encodings and fee rule were read from serum-dex commit `276b2c6`
(`dex/src/instruction.rs`, `state.rs`, `matching.rs`, `fees.rs`).
