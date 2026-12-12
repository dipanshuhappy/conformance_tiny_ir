# serum_numeric

Numeric accounting coverage for **Tiny** (the checker), on the deprecated
Serum DEX v1 (`4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn`). The subject
under test is Tiny's verdict: Pass, a Known Fail, or Undecidable (CantTell),
and whether each one is honest.

Its own workspace root and `Cargo.lock`, like `solana_litesvm` (litesvm
0.18 / agave 4.3). It reuses by path: `serum_demo` (market schema, fixtures),
`solana_observe` (codecs, `observe_account`), `conformance_lang` as
`tiny_ir`, and the ELF in `solana_litesvm/fixtures`. It edits none of them.

```sh
cd experimental/conformance_solana/serum_numeric && cargo test
```

## Where the bytes come from

- **Real execution.** The real 2020 ELF under LiteSVM: `InitializeMarket`,
  `NewOrder`, `MatchOrders`, `ConsumeEvents`, `SettleFunds` (encodings and
  account lists from serum-dex `276b2c6`). Every fee, deposit, vault and
  open-orders number in the trace tests is what the program wrote.
- **Real mainnet.** All 45 380-byte accounts of the v1 program (42 markets,
  3 zeroed), fetched read-only on 2026-12-06, slot 478309594
  (`fixtures/README.md`), and BTC/USDT's vaults (`serum_demo/fixtures`).
- **Planted local fixtures.** A real byte image with one word changed, to
  show a rule goes red. Each is labelled "planted" in its test.

Nothing is modelled by hand. The one model is the ghost's copy of the
program's fee rule (`arith::v1_taker_fee` / `v1_maker_rebate`, from
`fees.rs`), like `serum_demo`'s copy of `create_program_address`. The real
program checks it: the per-op rule compares it with what the ELF booked.

## How it is built

Schema · Observe · Eval. Nothing new in the kernel.

- `camera`: bytes → photos. Each `u64` word is read twice: `<word>` by
  `U64LeNum` (a number; `Unknown` over 2^53) and `<word>_dec` by `U64Le`
  (digits; exact at any size; no order).
- `ghosts`: computed facts. A step reads **bytes**, not photo numbers,
  computes in `u64`/`u128`, and writes through `arith::exact_num` — the same
  guard as `U64LeNum`. A step that cannot compute writes nothing.
- `ghosts::fold_trace`: the trace fold (the `solana_litesvm` shape: one
  photo per step, plus history only a sequence holds).
- `rules`: `eq_field`, `ge_field`, `le_field`, `one_of_atoms`, `each`,
  `when`, on ordinary paths and `#` ghost places. Eval only compares.

## Results

Region 1 = the program enforces it in each operation. Region 2 = it holds
only across a sequence or the whole ledger, and no single operation sees
it. Region 3 = honest CantTell.

| Property | Arithmetic (real values) | Tiny verdict | Region | Test |
|---|---|---|---|---|
| (a) per-op fee | big fill: notional 100 000; taker ⌈22 bps⌉ = 220, rebate ⌊3 bps⌋ = 30, booked 190. 1-lot fill: 1 000 → ⌈2.2⌉ = 3, ⌊0.3⌋ = 0, booked 3 | Pass on every real match | 1 | `a_rounding::per_op_fee_rule_passes_on_every_real_match` |
| (a) textbook floor model `⌊N·fee_rate_bps/10⁴⌋` | ⌊100 000·22/10⁴⌋ = 220 ≠ 190. The ELF does not read `fee_rate_bps`: 0, 22 and 10 000 book the same | Fail, `market.pc_fees_accrued`, every match | — (not the v1 rule) | `floor_model_fails_on_every_real_match`, `market_fee_rate_bps_does_not_change_booked_fees` |
| (a) rounding residue | after k 1-lot fills: booked 190 + 3k, exact 190 + 1.9k. The residue is one-sided (in the exchange's favour) and grows 1.1 per fill | candidate "rounded once": Pass at k = 0, Fail from k = 1. Law "under one unit per rounding": Pass | 2 | `rounding_residue_grows_and_tiny_reports_it`, `one_fill_has_no_accumulated_residue`, `planted_fee_totals_outside_the_bound_fail` |
| (b) coin lot alignment | `max_qty` is in lots: deposit = lots · 9 999 (1 → 9 999, 1 000 003 → 9 999 029 997); `max_qty = 0` → `InvalidArgument` | Pass on every real step; planted +1 → Fail `#…/coin_deposit_rem`, `#…/coin_vault_rem` | 1 (by construction: a misaligned coin size cannot be said) | `b_lots::*` |
| (b) coin alignment on mainnet | `coin_deposits_total mod coin_lot_size` = 0 on 42/42 markets | Pass ×42; zeroed (lot 0): Undecidable ×3 | 1 / 3 | `mainnet::coin_deposits_are_coin_lot_aligned_on_every_real_market` |
| (b) pc lot alignment (candidate) | a 1-lot bid deposits 1 000 + fee 3 = 1 003; mainnet: 30/42 markets have `pc_deposits_total mod pc_lot ≠ 0` | Fail on those exactly | — (not a law) | `pc_deposits_are_not_pc_lot_aligned_on_the_real_program`, `mainnet::pc_lot_candidate_…` |
| (c) books == vault | vault = Σ open_orders.native_total + fees_accrued, when no event is in flight | Pass on every quiet real step; planted OO +1, fees +1, vault −1 → Fail; one instruction's view → Undecidable | 2 | `c_conservation::*` |
| (c) lifetime | `deposits_total + fees_accrued` == vault + Σ withdrawals (fees stay in the v1 vault) | Pass on every real step; planted fees +1 → Fail; trace from mid-life → Undecidable | 2 | `the_real_ledger_balances_at_every_step`, `planted_unbalanced_ledgers_fail`, `a_trace_from_mid_life_…` |
| (d) 2^53 | see below | Undecidable, never a rounded Pass | 3 | `d_range_honesty::*` |
| (d) notional over u64 | `max_qty · limit_price` or `· pc_lot_size` overflows → ELF `Custom(34)` = `InsufficientFunds`; ledger unchanged | — | 1 | `the_real_program_refuses_a_notional_over_u64` |
| (e) lifetime average fee ≥ 50 | booked 190, 193, 196, 199 over 1, 2, 3, 4 orders: average 190, 96.5, 65.3, 49.75 | every op Pass; average Fail from the 4th order | 2 | `e_average_fee::*` |

### The headline: aggregate properties that a per-op check misses

- **Rounding.** Each `MatchOrders` books exactly the v1 rule (Pass, every
  step). The total drifts from the exact total by 1.1 per small fill. Only
  the fold sees the drift, and Tiny Fails the "rounded once" rule for that
  reason. The bounded law Passes, and it goes red if a planted total is
  outside its bound.
- **Conservation.** One instruction names one or two open-orders accounts.
  The books ghost is written only from **every** account, so the per-op
  view is Undecidable. A naive per-op sum ("vault = this account + fees")
  Fails a ledger the real program left legal (the maker's 30 000 coin is in
  the vault and in no account the taker's `NewOrder` names). That would be
  a wrong Fail.
- **Average fee.** Every operation charged a fee, and each fee was correct.
  The lifetime average still falls below the threshold at the 4th order.

### The 2^53 honesty demonstration

A naive checker reads `n as f64`. Above 2^53 that rounds, so it gives wrong
verdicts. Tiny writes `Unknown` there and answers Undecidable.

| Case | Exact | `as f64` | Naive | Tiny (number) | Tiny (exact ghost or digits) |
|---|---|---|---|---|---|
| mainnet CAgAeMD7qu `pc_deposits_total`, `multipleOf 10` | …804 002, rem 2 | …804 000, rem 0 | **Pass (wrong)** | Undecidable | Fail (`#…/pc_deposits_rem`) |
| planted BTC/USDT `coin_deposits_total` = smallest V > 2^53 with V mod 100 ≠ 0 and f64(V) mod 100 = 0 | rem ≠ 0 | rem 0 | **Pass (wrong)** | Undecidable | Fail (`#…/coin_deposits_rem`) |
| real 2^60 trade, pc vault planted +1 (an f64 step there is 256) | vault ≠ owed | equal | **Pass (wrong)** | Undecidable | Fail (`pc_vault.amount_dec`) |
| real 2^60 trade, unplanted | fee 2 190 550 858 753 010 < 2^53 | — | — | fee rule Pass (decided) | books and lifetime Pass on digits; Undecidable on numbers |
| `fee_rate_bps` ∈ [0, 10 000] at 2^53 / 2^53+1 / u64::MAX | — | — | — | Fail / Undecidable / Undecidable | — |
| `coin_lot_size` = u64::MAX | — | — | — | Undecidable | ghost `deposits mod u64::MAX` = 3 047 082 348 600, exact → Fail |
| 4 real mainnet markets have `pc_deposits_total` > 2^53 | — | — | — | `Unknown` exactly on those 4 | — |

**What this does not cover (a known gap).** `fee_rate_bps = u64::MAX` is
surely over 10 000, but Tiny answers Undecidable, not Fail. This is sound,
and it loses a verdict: `Unknown` does not keep the fact "over 2^53". A
lower bound in the photo would keep it. That is a design question for the
camera, so it is not done here.

### How the three-valued output guided the tests

- Wherever a ghost could not compute, the rule came back Undecidable: no
  history (a trace from mid-life), no complete open-orders set (one
  instruction), a lot size of 0, a value over 2^53. We kept those
  Undecidable answers and tested them. We did not force them to Pass or
  Fail.
- An Undecidable answer on a law that should decide meant that the photo was
  missing something. The digit readings (`_dec`) came from that: over 2^53,
  equality is still exact on digits. Order is not, so the order rules stay
  Undecidable.
- Some Fail answers were on rules the program does not keep: the floor fee
  model, pc lot alignment, and books == vault with no scope. These are
  findings about the rule, not about the program. They are kept as
  "candidate" schemas, so the reason for each Fail stays visible.
- Each law has a planted case that goes red. We also changed the ghost code
  on purpose (rounded `exact_num`, ignored completeness, floored the taker
  fee, let the notional wrap, set the remainder to a fixed 0, dropped the
  per-rounding terms from the bound, let `min_fees` ignore the order count).
  Each change made at least one test fail.

### Limits

- The lifetime fold counts every vault decrease as a withdrawal, because it
  does not see the wallets. A vault that is short is caught by the books
  law, not by the lifetime law (`planted_unbalanced_ledgers_fail`).
- The books law is stated only when no event is in flight (`when
  event_q.count == 0`). Without that scope, it is false right after a match
  (`books_law_without_scope_fails_while_events_are_in_flight`).
- Only the Base fee tier is exercised: no SRM/MSRM discount account.
  `SweepFees` is not run.
