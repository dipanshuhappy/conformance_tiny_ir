# Serum golden fixtures

Real mainnet-beta account data, fetched with `getAccountInfo` (`encoding: base64`)
from `https://api.mainnet-beta.solana.com`. Fetch date: 2026-12-06 (UTC, the
fetching host's clock), slots 478244671–478244916. The tests read these files
only; they never touch the network.

| File | Pubkey | Owner | Lamports | Bytes |
|---|---|---|---|---|
| `btc_usdt_market.bin` | `8AcVjMG2LTbpkjNoyq8RwysokqZunkjy3d5JDzxC6BJa` (BTC/USDT, deprecated) | `4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn` | 3535680 | 380 |
| `btc_usdt_coin_vault.bin` | `5piQPUuxpGR1HVDA7vMJneH3bcogmXJo7crgNmwaP49D` (market bytes 117..149) | `TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA` | 2039280 | 165 |
| `btc_usdt_pc_vault.bin` | `5Gb6ngdANPa3upkaGbcR9ib55PcsktDhiQcsVr3XCZhj` (market bytes 165..197) | `TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA` | 2039280 | 165 |

Full sha256:

```text
23735a8effac9e5016b569d2af407ab83f04ecc56187bc7cece64e9f7e8043cb  btc_usdt_market.bin
a1509069f823aed6dbbe10ca094745f8e6aae66170fabb96a9dc64e3c567e0cb  btc_usdt_coin_vault.bin
60b78675b87caedcf56d04c6907a93ae560b697c2fa84993f878376bbff1e056  btc_usdt_pc_vault.bin
```

All three report `executable: false`, `rentEpoch: 18446744073709551615`.

The program `4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn` is owned by
`BPFLoader1111111111111111111111111111111111` (the deprecated loader),
`executable: true`, 231288 bytes of ELF. serum-ts lists it as layout version 1
(`PROGRAM_LAYOUT_VERSIONS`): the 380-byte `MarketState` without
`referrer_rebates_accrued`.
