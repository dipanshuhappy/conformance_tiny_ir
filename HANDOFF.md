# HANDOFF — read this first, top to bottom

This document assumes you know nothing. It is the complete state of the
project as of 2026-12-06. Follow it line by line and you can continue the
work exactly where it stands.

---

## 1. What this project is

A tiny conformance **language** (not a checker for any one domain). Kernel
primitives: **Schema · Observe · Eval** — nothing else is kernel.

```text
Schema  = the law, as data (fields, invariants, predicates)
Observe = cameras: anything that honestly fills a photo (ValueCtx)
Eval    = a filter that scores a photo against a Schema
Photo   = ValueCtx: names → labels (Known / OneOf / Unknown / Absent /
          Record / Whole / no-label-at-all)
```

One line: Schema = region; Refine = `a → Score`; `when` picks a slice;
Rewrite = one write; a transition = one photo; Observe = fold (and computes,
as ghosts); Eval = filter.

Consumers so far: Rust structs (derive + build-time Unfold), JS/TS (Zod
frontend via napi host), YAML/JSON (SchemaData), and Solana
(`experimental/conformance_solana`).

## 2. The non-negotiable laws (break these and the work is wrong)

1. **Fail only Known-illegal. Unobserved ≠ Absent. Unknown ≠ Fail.** The
   checker never guesses. A camera that cannot read writes NOTHING and the
   rule stays open ("can't tell"), never a wrong verdict.
2. **γ is the meaning.** Every photo label = a set of possible real values.
   Eval may Pass only if everything in the box is legal, Fail only if
   nothing is. `conformance_lang/tests/gamma.rs` enforces this by opening
   every box — extend it when Eval's reading of photos changes.
3. **Sugar writes Schema. No kernel primitive for a business name.** No
   `uuid` arm, no `step` arm, no per-domain Invariant. Domain logic =
   consumer refines/closures or generated Schema data.
4. **Cameras never decide Pass/Fail.** They only emit photos.
5. **Red tests first.** Every law needs a test that fails for the *named*
   reason, plus planted-bug/mutation checks proving the test can go red.
6. **Observe computes, Eval compares.** Arithmetic/hashing/derivation lives
   in Observe steps writing **ghosts**; Eval only compares places.

## 3. Mandatory process (the user enforces these)

- **Read `.cursor/skills/tiny-ir-work/SKILL.md` BEFORE any code/DESIGN edit
  and AGAIN after, before saying done.** Both gates, every time. The law
  document is `DESIGN.md`.
- Discuss is the default. Code only after the user says implement / go.
  `stop` / `revert` / `don't code` / `think` → no leftover edits.
- **Never commit unless the user asks.** The user pushes himself with
  `git push origin --no-verify` (a GitGuardian pre-push hook blocks normal
  pushes; do not bypass it for him).
- No fake commit dates, ever (he asked once; the answer is no).
- If DESIGN's "Next" lists something you just shipped, fix DESIGN.
- The repo must contain zero references to Ampere/recon (done; keep it so).

## 4. Environment gotchas (you will hit all of these)

- If the `cargo` shim on your machine is broken, put the real rustup toolchain
  binaries first on `PATH` (`rustup which cargo` tells you where they are).
- Kernel workspace tests need the serde feature:
  `cargo test --workspace --features conformance_lang/serde`
  (running the whole workspace in one command can be very slow — the macros
  downstream tests compile sandboxes; run per-package when in a hurry).
- **`experimental/` is NOT in git** (`.git/info/exclude`). The entire Solana
  plugin exists only on disk. `git status` will not show it. Do not lose it.
- The napi host: `cargo build -p conformance_napi --release`, then
  `cp target/release/libconformance_napi.dylib conformance_napi/conformance.node`,
  then `cd conformance_napi && node test.mjs`. Zod: `cd conformance_zod && node test.mjs`.
- `experimental/conformance_solana` is its own cargo workspace. Inside it,
  `solana_litesvm` is ANOTHER nested workspace with its own `Cargo.lock`
  (root has `exclude = ["solana_litesvm"]`) because litesvm rides agave 4.3
  and mollusk-svm needs agave 4.4 — one lock cannot hold both. Root
  `cargo test` does NOT cover it: `cd solana_litesvm && cargo test`.
  Re-merge when litesvm targets agave 4.4 (noted in its TODO.md).
- Inside `solana_litesvm`, the kernel dep is keyed `tiny_ir`
  (`package = "conformance_lang"`) to dodge a cargo workspace-inference bug;
  code there imports `tiny_ir::…`. Drop the rename at re-merge.
- Solana RPC used throughout: `https://api.mainnet-beta.solana.com` via curl.

## 5. Repo map

```text
/ (root workspace — IS in git)
  DESIGN.md                 ← THE LAW. Read §Law, §Facts (γ table), §Observe.
  NOTES.md                  ← parked questions + decided directions
  HANDOFF.md                ← this file
  .cursor/skills/tiny-ir-work/SKILL.md   ← the gates
  conformance_lang/         ← the kernel
    src/ir.rs               Schema/Field/Invariant/Predicate/ValueCtx
    src/check.rs            Eval. resolve_path = longest flat key then
                            descend records. ALL readers resolve alike
                            (comparisons, predicates, the scored slot,
                            nested walks).
    src/observe.rs          Fact, put/fold, WireFragment, **joined()**
    src/ghost.rs            **GhostNs** (sha256 writer-derived #namespaces),
                            ValueCtx::ghost — the only door to # keys
    src/photo.rs            from_json + seat laws (refuses `#` from
                            messages; refuses flat dotted key beside its
                            prefix key — one path one meaning)
    src/frontend.rs         SchemaData/InvData/**Defs** (duplicate alias with
                            different body = loud RuleClash; same body = same
                            rule) + SchemaData::content_id() = sha256 of
                            canonical serialization
    src/unfold.rs           build-time AST camera (path split, loops star
                            cap 32, follow depth 8, forget what it can't read)
    src/step.rs             Observe monad: unit/then/or/star + law tests
    src/stdlib.rs           sugar: one_of, when, eq_field/le/lt/ge/gt_field,
                            is/in/range/multipleOf/length, each/item, defs…
    src/build.rs            downstream build.rs driver (feature `build`)
    tests/gamma.rs          THE ORACLE. duties flat + through records.
    tests/transition.rs     joined/ghost/drain at kernel level
  conformance_macros/       derive(Schema), #[transition], #[except],
                            #[reads]/#[writes], #[matches], config tests
  conformance_napi/         napi host (JS ⇄ kernel), test.mjs
  conformance_zod/          full Zod frontend (index.mjs, pattern.mjs),
                            oracle test vs Zod (~23k checks)
  examples/payment/         test-replacement demo (build + runtime checks)

experimental/conformance_solana/  (own workspace — NOT in git)
  solana_observe/           cameras: observe_account (fixed), observe_packed
                            (Borsh), observe_envelope, observe_instruction,
                            spl.rs (hand SPL schemas + COption tag ghost),
                            Codec incl. U8Num + U64LeNum (numbers that enter
                            an order; >2^53 → Unknown, never rounded)
  solana_idl/               Anchor/Shank/Codama IDL → Schema+Codecs.
                            instruction_spec: signer/writable, has_one
                            (eq_field), PDA rule + observe_pdas step
                            (ghost ns = pda_ns(pda), key "address")
  solana_mollusk/           execution camera: observe_execution = run one ix
                            under Mollusk, joined([pre,data,post]); failed
                            run seats NO post. Real SPL ELF in tests.
  solana_litesvm/           NESTED WORKSPACE. trace camera: observe_trace =
                            sequence → steps (joined incl. **prev** window
                            part) + summary (history ghosts). First history
                            fold: close-resurrection
                            (GhostNs "solana:trace close-resurrection v1").
                            Also the Serum loader experiment (level 2: the
                            2020 ELF RUNS InitializeMarket under LiteSVM).
  serum_demo/               golden mainnet fixtures: deprecated Serum DEX
                            (program 4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn,
                            NO IDL exists — hand schema like spl.rs).
                            MarketState V1 (380B) schema + laws + vault-signer
                            ghost (GhostNs "serum:vault-signer v1").
                            Fixtures: BTC/USDT market
                            8AcVjMG2LTbpkjNoyq8RwysokqZunkjy3d5JDzxC6BJa +
                            its two vaults (pubkeys/hashes in fixtures/README).
  TODO.md / README.md       per-plugin status; keep honest.
```

## 6. The big design decisions and WHY (do not relitigate casually)

1. **A transition is one photo.** `joined([("pre",a),("data",d),("post",b)])`
   seats parts as members of one ValueCtx. No transition clock, no new Eval.
   Part names supply the prefix; member names are BARE (a flat dotted member
   like "data.amount" inside part "data" is unreachable — by design: one
   path, one meaning). The old `Rewrite{field,pred,then}` survives only as
   Unfold's micro-case at one `=`.
2. **Ghosts.** A computed fact (PDA address, expected balance, COption tag,
   history verdict) is not a message field. It is written via
   `ctx.ghost(&ns, member, fact)` under `#<sha256-prefix>/<member>`, where
   ns = `GhostNs::derive(descriptor)` — the name derives from the WRITER
   (KERI's autonomic-namespace idea). Message seats refuse `#`, so ghosts
   cannot be spoofed or squatted. Rule and writer are generated together so
   they agree on the name by construction.
3. **Names: hash content, not position.** Definitions (rule bodies, schemas,
   step descriptors) get content hashes (defs clash law, content_id).
   Positions (pre.amount) stay nominal strings guarded by seat-time laws
   (one writer, one meaning, loud clashes). **Binders/De Bruijn are parked**
   (NOTES has the full rationale): trigger = rule authors needing position
   arithmetic in spliceable rule libraries, or fold-expressions in YAML.
   Traces did NOT trigger it: the fold camera keeps position arithmetic in
   Observe (`prev` is just a loop variable).
4. **The fold camera** (NOTES, built in solana_litesvm): the camera walks a
   sequence, re-seats a window part per step, folds history into summary
   ghosts. Schema stays nominal. No fold vocabulary/menu — one real rule
   first, hand-written (currently: close-resurrection). A hook API for
   consumer-supplied steps is still unbuilt on purpose.
5. **Honesty rules for cameras** (every camera obeys): Known only when sure;
   Unknown when present-but-unreadable; nothing when unlooked; Absent only
   when the camera looked and the thing surely is not there (e.g. slot past
   the end of real data). Failed execution → no post part. Numbers that
   enter an order decode as numbers (U64LeNum) with >2^53 → Unknown.
6. **Dual cameras per schema are normal.** Fixed vs packed are alternative
   views; envelope+account merge; joined composes photos; a rule stated from
   two seats may report one violation twice (never in disagreement) — this
   is accepted and tested (nested_idl.rs).

## 7. Test counts as of handoff (all green, clippy clean everywhere)

```text
root repo:   conformance_lang 195 (with serde) · macros/napi/payment 14
             node: conformance_napi test.mjs + conformance_zod test.mjs all pass
solana root: 148  (observe/idl/mollusk/serum_demo)
solana nested (solana_litesvm): 12
```

Verify with:
```bash
cd <repo> && cargo test -p conformance_lang --features serde
cd experimental/conformance_solana && cargo test && cargo clippy --tests
cd solana_litesvm && cargo test && cargo clippy --tests
```

## 8. Git state (IMPORTANT)

- Repo on GitHub: `dipanshuhappy/conformance_tiny_ir`. Push with
  `git push origin --no-verify`.
- The work described in this document is now **committed and pushed**: the
  kernel session (transition/joined, ghost.rs, predicate resolution, seat
  laws, Defs/content_id, gamma + tests) and the DESIGN/NOTES updates, plus
  the whole Solana session work, which was previously hidden from git.
- `experimental/` used to be hidden in `.git/info/exclude` and is now tracked.
  `.gitignore` ignores `target/` at any depth, so nested build output in
  `experimental/*/target` stays out; keep it that way.
- Do NOT commit or push without the user's word.

## 9. Delegation setup (how coding gets done now)

- The user wants implementation coded by a strong model via pi-extended-teams:
  `spawn_agent` with `model_slot: "write-feature"`. The slot mapping lives in
  the local pi-extended-teams settings, outside this repo.
- Spawn with: cwd = the workspace being edited; `checks` = root cargo test +
  clippy; a prompt containing the skill-gate requirement, exact lane (files
  it may touch), red-first test demands, mutation-check demands, "stop and
  report blocked rather than fake", and "do NOT commit".
- Supervision lessons already learned (keep applying): approve lane
  expansions explicitly and narrowly (e.g. U64LeNum); children correctly
  rejected camera-retypes-photo and real-field-as-ghost; nested-workspace
  was the correct answer to a real version wall; a test must assert observed
  reality (a refusal is a fact to pin, not an #[ignore]).

## 10. The latest thread: Serum archaeology (context for next steps)

- The user gave program `4ckm…` ("deprecated protocol"). Recon: it is the
  OLD Serum DEX (2020, pre-Anchor, deprecated loader BPFLoader1111…, ELF is
  the program account's own data, saved as fixture). 30 deprecated markets
  in serum-js's markets.json; BTC/USDT fixture judged — all laws pass, and
  the vault-signer ghost matched the real on-chain vault owner.
- Loader experiment: the 2020 ELF **executes** under LiteSVM AND Mollusk
  (level 2 = real InitializeMarket ran; transition photo checked; wrong
  loader = red). Serum's own runtime padding check agrees with our schema's
  padding law.
- Then the user brought tx
  `4taGRckJHmg5cwZSCT4WFx3NSpzMYqf8Ud71RvUmxzUBK9mPE6JgxCDTf6BohSU2teG9KV7qTs1MXk5gwNL3ykuz`
  (slot 435074547): **SettleFunds (tag 5)** on market `CTXjuu…` (COIN/WUSDT,
  388 bytes = MarketState **V2** — one extra u64 before the tail; our shipped
  schema is V1/380, so V2 is a known gap). Hand-verified through Tiny's
  laws: conservation exact (vault −106,704,432, wallet +106,704,432),
  vault signer derived from [market, nonce=2] = `BUruKax…` = observed, all
  padding/flags/self-address pass. **No invariant was broken** — deprecated
  ≠ disabled; the program is non-upgradeable and still works.
- Pending user-facing idea (NOT yet approved as a build): a
  **tx-meta camera** — `getTransaction` → preTokenBalances/postTokenBalances
  → `joined([pre, data, post])` — the cheapest camera (no SVM), photographs
  real mainnet history; this tx would be its golden fixture.

## 11. Next steps, in rough priority (none started)

1. **tx-meta camera** (above) — awaiting user go.
2. **RPC camera**: `getAccountInfo` → AccountEnvelope → observe_envelope
   (~30 lines + feature-gated HTTP; the judging side already exists).
3. **MarketState V2** schema + schema-selection-by-size in serum_demo;
   then the other 29 markets as fixtures.
4. Serum orderbook/queue slab schemas (critbit) — new camera territory.
5. Plugin leftovers (TODO.md): account metas as a 4th joined part
   ("accounts" with bare-named records), `prev2`, close+revive inside one
   transaction, SPL/Shank 1-byte instruction tags, Codama instructions.
6. Kernel parked: trace-hook API (waits for a consumer-supplied-step need),
   binders (trigger in NOTES §"Do names need binders"), Zod item 6
   (z.date/Map/Set/bigint — recommendation: drop; user never confirmed).
7. Packaging (crates.io + npm with .d.ts/prebuilt .node) — discussed, never
   scheduled.
8. Housekeeping: delete empty `for_all` GitHub repo/remote; GitGuardian
   approval for the repo.

## 12. How to continue, concretely

1. Read SKILL.md, DESIGN.md (§Law, §Facts, §Observe), NOTES.md. In the
   plugin: README.md + TODO.md, then spl.rs, transition_drain.rs,
   solana_mollusk/src/lib.rs, solana_litesvm/src/lib.rs, serum_demo/src/lib.rs
   — in that order; they are each ~1 screen of law-dense code.
2. Run the verify commands in §7. All green before you change anything.
3. Ask the user what's next (likely §11.1). Lock the law in discussion,
   get an explicit go, write the red test, then build.
4. When delegating: §9. When in doubt about a verdict: §2 — if you cannot
   prove Known-illegal, the answer is "can't tell", and that is a feature.
