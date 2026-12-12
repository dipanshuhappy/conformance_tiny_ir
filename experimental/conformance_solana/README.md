# conformance_solana (experimental)

A plugin for the conformance language: **Schema · Observe · Eval** on Solana
accounts and instructions. It is not a second checker and adds no kernel arms.
Every camera here only emits `Fact`s into a `ValueCtx`; Eval is the kernel's
`eval_schema` / `eval_rewrite`. The camera never decides Pass / Fail.

| Crate / module | Role |
|---|---|
| `solana_observe` | `Codec` / `Codecs`; `observe_account(schema, codecs, bytes)` for fixed layouts (declared `Field::wire`); `AccountEnvelope` + `observe_envelope` (owner, lamports, executable, data_len, then the data); sugar `account_field` / `path_field` / `tag_field`; `repr_c_offsets` / `repr_c_width` for bytemuck / zero-copy structs. |
| `solana_observe::packed` | `Layout` + `observe_packed(codecs, layouts, bytes)`: Borsh layouts whose extents come from the data (Option tag, Vec / String length), seated with one `WireFragment`. |
| `solana_observe::instruction` | `Instruction` / `AccountMeta` + `observe_instruction`: one photo with `program_id`, `data.*`, and `accounts.<name>` records (optionally carrying each account's own photo). |
| `solana_observe::spl` | Hand-written SPL Schemas: `spl_token_account_schema` (165), `mint_schema` (82), `multisig_schema` (355), `token2022_account_schema` + `observe_token2022` (TLV extensions). |
| `solana_mollusk` | Mollusk camera: `observe_execution` runs one instruction under Mollusk and seats `joined([pre, data, post])` for one watched account (`post` only when the program succeeded; `data` is `observe_packed` over the instruction data). |
| `solana_litesvm` | LiteSVM trace camera (own workspace, see Run): `observe_trace` executes a transaction sequence in order and seats one `joined([pre, data, post, prev])` per step for one watched account (`prev` = the last `post` seated; `post` only on success; a gone account's `post` is zero bytes, every field Absent), plus a `summary` photo of folded history ghosts (`close_resurrection_ns()`: `resurrected_after_close`). |
| `serum_demo` | Golden mainnet fixtures: the deprecated Serum DEX v1 `MarketState` (hand-written schema, no IDL exists), its two vaults, and the vault-signer ghost step. See "Serum (deprecated DEX) golden demo" below. |
| `solana_idl` | IDL frontend (sugar: writes Schema). `account_spec` / `instruction_spec` / `event_spec` from Anchor 0.30+, legacy Anchor (< 0.30), Shank, or Codama JSON → `Schema` + `Codecs` + `Layout`s for the cameras above. `account_schema(idl, name) -> (Schema, Codecs)` is the fixed-camera wrapper. See "IDL frontend" below. |

## Bug classes caught

1. **Fake token account** (first real bug class). An account with the exact
   165-byte SPL layout, owned by an attacker program. Every wire field reads
   fine; `owner_program ∈ {TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA}` Fails
   — exactly one Fail, on `owner_program`
   (`tests/spl_token_account.rs::fake_token_account_fails_on_owner_program`).
   The same account carried inside an instruction photo Fails on
   `accounts.source.owner_program`
   (`tests/spl_transfer_instruction.rs::fake_source_account_fails_inside_instruction_photo`).
2. **Missing signer.** SPL Token `Transfer` (tag 3) where the owner account is
   passed but did not sign. Schema: `accounts.owner` gets
   `when(pred_eq("data.discriminator", "3"), nested(Signer))` with
   `Signer.is_signer ∈ {"true"}`. Exactly one Fail, reported on
   `accounts.owner`, message naming `is_signer`
   (`tests/spl_transfer_instruction.rs::unsigned_transfer_fails_on_owner_is_signer`).
   `when` wrapping `nested` collapses to the first inner message at the outer
   key; an unconditional `nested` reports the full path
   (`accounts.source.owner_program`).

3. **From an IDL alone** (`solana_idl`, no hand rules):
   - **Wrong discriminator / type confusion**: another account type's (or
     event's) bytes → one Fail on `discriminator`
     (`escrow_account.rs::escrow_wrong_discriminator_fails_on_discriminator`,
     `escrow_event.rs::wrong_event_discriminator_fails_on_discriminator`).
   - **Enum out of range**: `Escrow.status = 3` → one Fail on `status` in
     both cameras; inside a nested struct → on `cfg.mode`
     (`escrow_account.rs::escrow_status_out_of_range_fails_on_status`,
     `nested_idl.rs::nested_enum_out_of_range_fails_on_cfg_mode`).
   - **Missing signer**: `take` with `taker` not signing → one Fail on
     `accounts.taker` naming `is_signer`
     (`escrow_instruction.rs::unsigned_taker_fails_on_taker_is_signer`).
   - **Non-writable write target**: `escrow` passed read-only → one Fail on
     `accounts.escrow` naming `is_writable`
     (`escrow_instruction.rs::readonly_escrow_fails_on_escrow_is_writable`).
   - **`has_one` violation**: the escrow's stored `maker` is not the `maker`
     account passed — one Fail on `accounts.escrow.maker` (`eq_field`,
     gated by the instruction tag; without the escrow's own photo attached
     the rule is open, never a guess)
     (`escrow_instruction.rs::has_one_mismatch_fails_on_the_stored_field`).
   - **Wrong PDA**: the escrow is not at the address its seeds derive —
     `observe_pdas` writes a ghost under its writer-derived namespace
     (`pda_ns(pda).key("address")`, a `#…` key; sha256 bump walk, on-curve
     hashes stepped past), the rule is `eq_field` against it; one Fail on
     `accounts.escrow.pubkey`. An unreadable seed leaves it open
     (`escrow_instruction.rs::an_escrow_at_the_wrong_address_fails_the_pda_rule`).
   - **Drain bug**: `post.amount ≠ pre.amount − data.amount` — the transition
     is one photo (`joined([pre, data, post])`), an Observe step computes the
     expectation and writes it as a ghost, the rule is `eq_field`; the owner
     is frozen with `eq_field("pre.owner")` and a Frozen vault's amount with
     `when(pre.state == "2", …)` — no arithmetic in Eval, no transition
     clock (`transition_drain.rs`, all five cases).
   - **COption tag ∉ {0, 1}**: the tag is not a message field (it overlaps
     the COption span), so the fixed camera writes it as a ghost fact
     (`coption_tag_ns().key(field)`) and the generated rule holds it to
     {0, 1} — Known-illegal now, not a decode shrug
     (`spl_token_account.rs::a_coption_tag_outside_zero_one_is_known_illegal`).
   - **3-of-2 multisig**: `m ≤ n` as `le_field` — counts are numbers now
     (`Codec::U8Num` → `Fact::Num`), since order is about numbers and the
     digits as text would order wrongly
     (`spl_mint_multisig.rs::multisig_m_greater_than_n_fails_on_m`).
   - **Borsh-vs-bytemuck mis-decode**: zero-copy bytes read with Borsh
     offsets decode cleanly to wrong values (`c = 1`, not `9`); the
     `serialization: "bytemuck"` marker selects `#[repr(C)]` offsets
     (`bytemuck_idl.rs::borsh_spec_misdecodes_bytemuck_bytes`).

4. **Drain bug against the real SPL Token program** (`solana_mollusk`).
   The `transition_drain.rs` schema and expectation ghost, with Mollusk
   executing the real SPL Token ELF (`mollusk-svm-programs-token`) and the
   camera supplying `pre` / `post` bytes. A real Transfer of 50 passes
   (`post.amount = 950`); an instruction photo that claims 60 while 50 ran
   → one Fail on `post.amount` naming `940`; a run the program refuses
   (owner not signing, overdraw) seats no `post` → the rule is open, never a
   guess (`solana_mollusk/tests/spl_transfer_drain.rs`).

5. **Bugs in a sequence** (`solana_litesvm`, real token program at
   `Tokenkeg…` under LiteSVM — with LiteSVM's mainnet features that is
   p-token). The schema stays nominal; the camera seats the window and
   folds the history (`solana_litesvm/tests/spl_token_trace.rs`).
   - **Mid-trace deposit**: `post.amount le_field("prev.amount")` — the
     account never gains. Withdraw 50, MintTo 200, withdraw 100 → exactly
     one Fail, on step 1's `post.amount`: `` `post.amount` = 1150, not <=
     `prev.amount` = 950 `` (`a_mid_trace_deposit_fails_on_that_step`).
     Step 0 has no `prev`: open. A refused middle transfer seats no `post`,
     and the next step's `prev` is the last good post: no Fail
     (`a_failed_middle_step_seats_no_post_and_prev_skips_it`).
   - **Close, then resurrect**: the fold writes the ghost
     `resurrected_after_close`; the rule is `one_of(["false"])` on
     `Trace.summary`. Drain, CloseAccount, then System CreateAccount + SPL
     InitializeAccount at the same address → `"true"` → one Fail on the
     `#…/resurrected_after_close` key
     (`a_resurrected_account_fails_the_history_rule`). Closing last →
     `"false"` → Pass. A trace that never closes writes no ghost → open.

Also red-tested: SPL `state ∈ {1,2}`, `data_len ∈ {"165"}`, frozen-amount
rewrite, Mint `is_initialized`, Multisig `m` / `n` ∈ 1..=11 and
`is_initialized`, Token-2022 `account_type = 2` (when present).

## Camera facts

- Kernel positions are **1-based** (tiling Fails `pos == 0`). Byte offset `k`
  is `pos k + 1`.
- **Numbers**: integer codecs write strings (`"950"`), except `U8Num` and
  `U64LeNum`, which write `Fact::Num` — for integers that enter an order
  (`le_field`). `U64LeNum` is exact up to 2^53; a larger value is `Unknown`,
  never a rounded number. A schema that orders a field overrides its codec
  (the shipped SPL `amount` stays a string).
- **Fixed layouts**: declared geometry lives in `Field::wire`; `eval_schema`
  scores it as `at` / `width`, tiling reads `ctx.wire` against
  `schema.width`. Slot past the end → `Absent` (no geometry). No codec →
  `Unknown`. No geometry → no write (unobserved). Codec cannot read the slice
  (bool ∉ {0,1}, COption tag ∉ {0,1}, wrong length) → `Unknown`, not `Fail`
  — but a COption's tag is also written as a ghost fact, and the generated
  rule makes an illegal tag a real Fail.
- **Envelope** keys are values only (`Locator::Path`, no geometry):
  `owner_program` (base58), `lamports`, `executable`, `data_len`,
  `rent_epoch` (only when reported). A data-only photo leaves them unobserved
  → Undecidable, never Fail.
- **Packed (Borsh)**: the camera reads each tag / length, builds only the
  branch that happened as one `WireFragment` (`emit` per top-level field,
  `concat` in wire order), seats it at pos 1, then puts values. `Option` None
  → `Absent` with extent 1; Some → value, extent 1 + payload. `Vec` / `Array`
  → `Fact::Array`. `String` → `Lit` (invalid UTF-8 → `Unknown`, walk goes
  on). `Struct` → `Fact::Record` (for `nested(schema)`). Unit enum → variant
  index `Lit`; data variant → `Record { variant, ..payload }`. Bytes end
  inside a field → that field `Absent`, later fields unobserved. Option tag ∉
  {0,1} or enum index out of range → `Unknown`, later fields unobserved (the
  extent is unknowable). Geometry is per top-level field (a `Record` holds
  values only). Codec keys: `Struct` adds `.<field>`, `Enum` adds
  `.<variant>`, elements share their container's key.
  Example: `Vault { owner, count: Option<u64>, names: Vec<String>, flag }` —
  `flag` is at pos 51 with `count = None` and pos 59 with `Some`.
- **Instruction**: `observe_instruction(data_codecs, data_layouts, ix,
  names, photos)`. `data.*` keys come from `observe_packed`; geometry is
  relative to the instruction data. `accounts.<name>` = `Record { pubkey,
  is_signer, is_writable, ..account photo values }` (meta keys win a clash). A
  name with no `AccountMeta` → `Absent`.
- **Token-2022**: base 165 bytes as SPL; `account_type` at byte 165
  (`when(defined, one_of(["2"]))` — a 165-byte account has no type byte, so
  Absent is legal); TLV from byte 166, each entry one `emit(key, 4 + len)`
  seated at pos 167. The key is the Schema field whose `Locator::Tag` is the
  type id, else `tlv.<id>`. Decoded: TransferFeeAmount (2), ImmutableOwner
  (7), MemoTransfer (8); any other type → `Unknown`. Type 0 ends the walk. A
  TLV running past the buffer → `Absent`, later entries unobserved. Tag fields
  the finished walk never met → `Absent`. `schema.width = None`.
- **repr(C)**: `repr_c_offsets` gives aligned offsets; the padding is a
  tiling hole (`{u8, u64, u16}` → 0, 8, 16; width 24).

## IDL frontend (`solana_idl`)

Sugar: it **writes** Schema from existing arms (`one_of`, `nested`, `when`,
declared geometry). No new Invariant kind, no second checker. Generated
Schema is never hand-edited; hand rules are added on top (push more
`Field`s / invariants onto the returned `schema`).

| Entry point | Output | Camera |
|---|---|---|
| `account_spec(idl, "Escrow")` | `AccountSpec { schema, codecs, layouts, serialization }` | `observe_account` when `schema.width.is_some()`, else `observe_packed(codecs, layouts, ..)` |
| `instruction_spec(idl, "take")` | `InstructionSpec { schema, data_codecs, data_layouts, account_names, relations, pdas }` | `observe_instruction(data_codecs, data_layouts, ix, account_names, ..)` |
| `event_spec(idl, "Taken")` | `EventSpec { schema, codecs, layouts }` | either (log camera: `TODO.md`) |
| `account_schema(idl, "Vault")` | `(Schema, Codecs)` — codecs of the fields the fixed camera seats | `observe_account` |

**Dialects** (detected by shape):

- **Anchor 0.30+** (`address` or `metadata.spec`): `accounts[]` / `events[]`
  list `discriminator`; structs in `types[]`; `pubkey`;
  `{"defined": {"name"}}`; `serialization: "bytemuck" | "bytemuckunsafe"`
  on the `types[]` / `accounts[]` entry.
- **Anchor legacy** (< 0.30, neither marker): inline account `type`,
  `publicKey`, `{"defined": "X"}`, camelCase names (mapped back to
  snake_case: `mintA` → `mint_a`), `isMut` / `isSigner`, inline event
  `fields`. No discriminators in the file: `sha256("account:<Name>")[..8]`,
  `sha256("global:<snake_name>")[..8]`, `sha256("event:<Name>")[..8]`. No
  zero-copy marker → Borsh (a legacy zero_copy account is mis-decoded; see
  the bytemuck bug class).
- **Shank** (`metadata.origin: "shank"`): legacy shape, **no**
  discriminator (data at byte 0). Instructions → `Unsupported`.
- **Codama** (`kind: "rootNode"`): `program.accounts[]` only. Names map back
  to Rust (`escrow` → `Escrow`, `feeBps` → `fee_bps`). Discriminator at
  offset 0 from `fieldDiscriminatorNode` (first field, `bytesValueNode`
  default) or `constantDiscriminatorNode`; none → no `discriminator`
  field, data at byte 0. Unsupported nodes: `TODO.md`.

The three escrow fixtures (`escrow_v30.json`, `escrow_legacy.json`,
`escrow_codama.json`) produce field-for-field the same `AccountSpec`.

**Generated** (each with a red test):

| IDL fact | Schema |
|---|---|
| discriminator | `discriminator` at 0..8, `one_of([hex])` |
| unit-only enum | 1 byte, `Codec::Enum`, `one_of(["0", …, "n-1"])` (both cameras: always 1 byte) |
| `defined` struct | `nested(<Type>)` on the field (packed `Fact::Record`); in the fixed prefix also flat leaves `terms.fee_bps` with geometry (the struct field itself has none — it would overlap its leaves) |
| instruction | `data.discriminator ∈ {hex}`; args `data.<arg>` after byte 8; per signer / writable account `accounts.<name>`: `when(data.discriminator == hex, nested({ is_signer ∈ {"true"}, is_writable ∈ {"true"} }))` (optional accounts: none) |
| `relations` (0.30+: on the target, `maker.relations = ["escrow"]`) | `Relation { account: "escrow", field: "maker" }` — parsed only |
| `pda.seeds` | `PdaSpec { account, seeds: [raw seed JSON] }` — parsed only |

**Layouts**: every top-level field in order (`Fixed(n)` for fixed ones,
`Option` / `Vec` / `String` / `Struct` / `Enum` / `Array` of variable
elements), stopping only at an unsupported type (a later layout could not be
seated). Codec keys follow layout paths (`terms.fee_bps`,
`state.Filled.price`, tuple fields `state.Partial.0`). Fixed-width arrays
are one `Bytes` slot in both cameras. `bytes` is `Vec<u8>`.

**Bytemuck**: `#[repr(C)]` offsets via `repr_c_offsets` after the 8-byte
discriminator (struct alignment applies from byte 8). Sizes / aligns: u8 /
i8 / bool 1/1, u16 2/2, u32 / f32 4/4, u64 / i64 / f64 8/8, u128 / i128
16/**8** (SBF), pubkey 32/1, arrays = element align, nested struct = max
field align. `{ a: u8, b: u64, c: u16 }` → 8, 16, 24, width 32 (Borsh: 8,
9, 17, width 19). Always fixed width; `layouts` is empty (`observe_packed`
reads Borsh, which has no padding). Enums / options / vecs / strings in a
bytemuck struct stop the layout. `serialization: "custom"` → only the
discriminator is read.

**Unobserved, not Fail**: an unsupported type (generics, `hashMap`, alias,
unknown Codama node, a `defined` name not in `types[]`, recursion past depth
8) leaves its field without geometry or layout; later fields are unseated.
Data-enum index out of range is `Unknown` in the packed camera (no
invariant is generated for data enums).

## Serum (deprecated DEX) golden demo

`serum_demo` judges **real** mainnet state, offline, from checked-in
fixtures (`serum_demo/fixtures/README.md`: pubkeys, fetch date, slots,
hashes): the deprecated BTC/USDT market
`8AcVjMG2LTbpkjNoyq8RwysokqZunkjy3d5JDzxC6BJa` (380 bytes, owner
`4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn`) and its two vault token
accounts. Serum predates Anchor, so the schema is written by hand, like
`solana_observe::spl`.

**Layout.** `MarketState` as in serum-dex's initial release (`276b2c6`) and
serum-ts `_MARKET_STAT_LAYOUT_V1`: `b"serum"` · 46 u64 words · `b"padding"`
= 380 bytes. Master's `state.rs` adds `referrer_rebates_accrued` (word 46,
388 bytes); the v1 deployment does not have it.

**Laws** (`market_schema`, `width = 380`, tiling):

| Field | Law | Bug class |
|---|---|---|
| `head` / `tail` | `one_of` hex `serum` / `padding` | `check_account_padding` |
| `account_flags` | `one_of ["3", "131"]` | `Initialized\|Market`, or `+Disabled` (a dead market is still legal) |
| `own_address` | `eq_field("address")` (seated by the fetcher) | fake market |
| `owner_program` | `one_of [4ckm…]` | `MarketState::load` owner check |
| `coin_lot_size`, `pc_lot_size` | integer, `≥ 1` | |
| `fee_rate_bps` | `0 ≤ x ≤ 10000` | a fee over 100% is Known-illegal |
| mints, vaults, queues, bids, asks | `defined` | |

**Cross-account, one photo** (`market_and_vaults` →
`joined([market, coin_vault, pc_vault])`, then the vault-signer step;
`market_vaults_schema`): `coin_vault.mint == market.coin_mint`,
`pc_vault.mint == market.pc_mint`, and each vault's SPL `owner` equals the
**ghost** `GhostNs::derive("serum:vault-signer v1")/address`. The step
reads `market.address`, `market.owner_program` and
`market.vault_signer_nonce` and computes
`create_program_address([market, nonce as u64 LE], program)` — sha256 of
the seeds, the program id and `"ProgramDerivedAddress"`, valid only off the
ed25519 curve. On mainnet it derives
`4rJea7ape61LD6CredX9Xd5mWpKQiJrcWwencsUe1s5r`, both vaults' owner. A hash
on the curve writes nothing: the owner rules stay open (for this market,
nonces 1–3 are curve points).

Per-part laws (`market_schema`, `spl_token_account_schema`) are judged on
each part's own photo: geometry is a fact of a part's frame and does not
join.

`serum_demo/tests/golden.rs`: golden pass (0 fails, 0 undecided, for the
market, both vaults and the joined photo); planted bugs, each failing on its
named field only — head byte (`head`), flags = 5 (`account_flags`), a
foreign `own_address` (`own_address`), fee 20000 (`fee_rate_bps`), lot size
0 (`coin_lot_size`), a foreign owner program (`owner_program`), swapped
vault fixtures (`coin_vault.mint`, `pc_vault.mint`), nonce 4 — off the
curve, wrong key (`coin_vault.owner`, `pc_vault.owner`); a truncated
market — the tail is Absent, the camera looked (`tail`).

### Execution experiment: the 2020 ELF, deprecated loader

The program account's data is a 231288-byte ELF (rust-bpf v0.12,
solana-sdk 1.3.4) owned by `BPFLoader1111111111111111111111111111111111`,
the deprecated loader (unaligned input serialization).

| Engine | Level 1: loads and invokes | Level 2: real `InitializeMarket` |
|---|---|---|
| LiteSVM 0.18.3 (agave 4.3) | **Yes.** `add_program_with_loader(.., bpf_loader_deprecated)` and a program account seated exactly as on mainnet both run it: empty data → `InstructionError(0, InvalidArgument)` (serum's own unpack failure; 235 CU on the mainnet seat). | **Yes.** Initial-release encoding (`[0] ++ u32 0 ++ lots, fee u16, nonce, dust`; 9 accounts, no rent sysvar — master's 10th account is refused with `NotEnoughAccountKeys`). Pre / post photographed by `serum_demo`'s schema: `pre.account_flags = 0`, `post.account_flags = 3`, `post.own_address == post.address`; the post market passes `market_schema`; the vaults' owner equals the ghost. A wrong nonce: the program refuses (`Custom(23)`), the post rules Fail. |
| Mollusk 0.18.1 (agave 4.4) | **Yes.** `add_program_with_loader_and_elf(.., LOADER_V1, elf)`: `Err(InvalidArgument)` after 235 CU. | Not asked; one test runs `InitializeMarket` only to pin the loader: with no accounts the aligned and unaligned layouts are identical, so only a call with accounts tells them apart (under V2 / V3 it fails `ProgramFailedToComplete`). |

Tests: `solana_litesvm/tests/serum_loader_experiment.rs` (nested
workspace; `serum_demo` is a path dev-dependency, no copy of the schema)
and `solana_mollusk/tests/serum_loader_experiment.rs` (reads the same ELF
fixture from `solana_litesvm/fixtures/`).

## Leftovers (not here; not faked)

- (Cross-field equality and order both ship now: `eq_field` / `le_field`.
  Multisig `m ≤ n` and `has_one` are bug classes above, not leftovers.)
- (Arithmetic transitions and COption tags ship now: the transition photo,
  ghost expectations and the COption tag fact are bug classes above. Bool
  and Borsh `Option` tags stay `Unknown` — those decoders consume the tag
  inside a 1-byte or variable-width slot and no fact is written for them
  yet; same ghost pattern when wanted.)
- **Account data length** on data-only photos: tiling scores spans, not tape
  length. With an envelope, `data_len` is scored (`one_of(["165"])`).
- **Geometry is self-seated.** The camera reads where the Schema / layout
  says, so `at` / `width` always Pass on observed slots; tiling still catches
  a fixed Schema whose spans overlap or run past `width`.
- **PDA seeds beyond `const` / `account`.** `observe_pdas` derives the
  address and writes the ghost field `pda.<account>`; the generated rule is
  `eq_field` against it. A seed kind it cannot read (`arg`, `pda.program`)
  leaves the rule open, never a guess.
- **SPL / non-Anchor instruction tags.** `instruction_spec` reads Anchor
  8-byte sighashes only; Shank's 1-byte `discriminant` (and other native tag
  schemes) → `IdlError::Unsupported`. Hand-written SPL rules stay in
  `solana_observe::spl`.
- **Nested-record position checks are Undecidable.** A `Fact::Record` holds
  values only, so a `nested` walk cannot score inner `at` / `width`; and
  each camera leaves the other camera's keys unobserved (packed: the flat
  `terms.*` leaves; fixed: the `terms` record) → Undecidable, never Fail.
- **Kernel reports `when`-wrapped nested failures under the outer key.**
  `when(P, nested(S))` (the instruction account rules) reports on
  `accounts.taker` with `is_signer` in the message; a plain `nested` (struct
  fields) reports the full path (`cfg.mode`).
- **Live cameras** — see `TODO.md`.

## Run

```sh
cd experimental/conformance_solana
cargo build && cargo test
```

Own `[workspace]`; depends on `../../conformance_lang` by path. No solana-sdk /
anchor. Only `solana_mollusk` pulls Mollusk (and the Solana SVM crates).

**Root `cargo test` does not cover `solana_litesvm`.** It is its own
workspace root with its own `Cargo.lock` (the root workspace excludes it):
every litesvm release is built on agave 4.3, and mollusk-svm needs agave 4.4,
so one lock cannot hold both. Run it on its own:

```sh
cd solana_litesvm && cargo test
```

That suite includes the Serum loader experiment (levels 1 and 2), which
reads `serum_demo` from the root workspace by path.
