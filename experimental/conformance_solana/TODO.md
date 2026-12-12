# TODO — conformance_solana

## Live cameras (later)

All of these are Observe backends filling the same photos; none adds an Eval.

- **RPC `getAccountInfo`**: base64 `data` + `owner` / `lamports` /
  `executable` / `rentEpoch` → `AccountEnvelope` → `observe_envelope`.
- (shipped: **Mollusk, one instruction** — `solana_mollusk::observe_execution`,
  `spl_transfer_drain.rs`. Instruction account metas are not seated in the
  transition photo; if wanted, a fourth part `accounts` with bare account
  names holding `{pubkey, is_signer, is_writable}` records.)
- (shipped: **LiteSVM, multi-transaction** — `solana_litesvm::observe_trace`,
  `spl_token_trace.rs`: per-step `pre` / `data` / `post` / `prev`, and one
  history fold, close-then-resurrect, as a summary ghost. More folds only
  with a real rule each.)
- **Re-merge `solana_litesvm` into the root workspace when litesvm targets
  agave 4.4.** Today it is its own workspace root (own `Cargo.lock`,
  root `exclude`): litesvm 0.18.x is on agave 4.3, mollusk-svm on 4.4.
  Re-merge also drops the `tiny_ir` dependency key (see its `Cargo.toml`).
- **Trace camera leftovers**: a close and a revival inside **one**
  transaction is not seen (the window is one transaction wide; the fold
  reads posts); a window wider than one (`prev2`) is not seated; the
  instruction account metas are not seated (as in `solana_mollusk`).
- (shipped: **Golden mainnet fixtures, Serum** — `serum_demo`: the
  deprecated BTC/USDT market and its two vaults, fetched from mainnet and
  judged offline; hand-written `MarketState` v1 schema, cross-account mint
  rules, the vault-signer ghost. README "Serum (deprecated DEX) golden
  demo".)
- **Golden mainnet fixtures, the rest**: SPL Token, Token-2022 with
  extensions, a Multisig, as captured fixtures. Serum leftovers: the queue /
  orderbook / open-orders accounts (`req_q`, `event_q`, `bids`, `asks`:
  header flags, padding frame) have no schema yet; master's `MarketStateV2`
  (v3 deployment, 388 + authorities) is not written; the vault-address law
  (`coin_vault.address == market.coin_vault`, the fetcher seating each
  vault's pubkey) is not seated; the other 29 deprecated markets are not
  fixtures.
- **Serum execution, level 2 leftovers**: `InitializeMarket` runs on the
  real 2020 ELF under LiteSVM and is judged pre / post. Not done: any
  later instruction (`NewOrder`, `MatchOrders`, `ConsumeEvents`,
  `SettleFunds` — they need open-orders accounts and token CPI), and the
  queue / orderbook accounts are not photographed. Mollusk is level 1 plus
  one loader-pinning `InitializeMarket`; no Mollusk transition photo.
- **CLI**: `observe <pubkey|file> --schema spl-token-account` → report.

## Parked (kernel)

Not expressible today; not faked. Each needs a kernel decision first.

- (shipped: `eq_field` / `le_field`; the transition photo (`joined`) with
  ghost expectations — the drain bug; COption tag ∉ {0,1} as a ghost fact.
  See the README bug classes.)
- Nothing currently parked on a kernel decision.

## IDL: unsupported Codama nodes

Each of these leaves its field unobserved (no geometry, no layout; later
fields unseated). Never an error that hides the other fields.

- `stringTypeNode` / `bytesTypeNode` without a `u32` size prefix
  (remainder-sized), `fixedSizeTypeNode` over anything but `bytesTypeNode`,
  `sizePrefixTypeNode` with a non-`u32` prefix.
- `numberTypeNode` big-endian or `shortU16`; `booleanTypeNode` /
  `enumTypeNode` / `optionTypeNode` with a non-`u8` size / prefix;
  `optionTypeNode { fixed: true }`; `zeroableOptionTypeNode`,
  `remainderOptionTypeNode`.
- `arrayTypeNode` with `remainderCountNode` or a non-`u32` prefix;
  `setTypeNode`, `mapTypeNode`, `tupleTypeNode` as a field type,
  `amountTypeNode`, `dateTimeTypeNode`, `solAmountTypeNode`,
  `hiddenPrefixTypeNode`, `hiddenSuffixTypeNode`, `preOffsetTypeNode`,
  `postOffsetTypeNode`, `sentinelTypeNode`, `enumTypeNode` variants of
  other kinds.
- Discriminators: `sizeDiscriminatorNode`; any discriminator at offset ≠ 0;
  `bytesValueNode` in `base64`.
- Not read at all: `instructions[]` (Codama instruction specs), `pdas[]`,
  `errors[]`, `additionalPrograms`; Codama has no events.

## IDL: other gaps

- **Event log camera**: `Program data: <base64>` log lines → `event_spec`
  photos (a live camera; the bytes are given by hand in tests today).
- **Anchor**: generic types (`generics`), `kind: "type"` aliases,
  `hashMap` / `hashSet` / `bTreeMap` / `coption`, custom discriminators of
  length ≠ 8, `pda.program`, legacy (0.29) `relations` (not read: the
  legacy fixture has none and the direction is unverified).
