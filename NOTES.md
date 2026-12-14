# Notes

Parked questions. Not law — the law is [DESIGN.md](DESIGN.md). Each section
says whether it is built.

## Can we hook onto a trace, and attach storage to it?

**Asked:** a trace is one path through the code that builds a message. Can a
trace carry its own storage?

**Short answer:** yes. Tiny already does a little of it, and the theory has a
name for doing more.

### What Tiny has today

- One path already has its own record. `Observation { label, ctx, rewrites }`
  in `conformance_lang/src/unfold.rs` is "one path's snapshot".
- `ValueCtx.excluded` is storage about the path's *history*: the literals this
  path has ruled out (the `else` of `kind == "hi"`).
- A `rewrite` sees two points of one trace: `pre` and the write.

So the hook exists. What it stores is small: the last value of each field, plus
what was excluded.

### Two different things "attach storage to a trace" can mean

1. **At build time — a ghost field.** Add a field to the photo that no real
   code has, written only by Observe. Examples: "which fields were written, and
   in what order", "was `validate()` called before `send()`". A rule on it is
   an ordinary `when` / `one_of`. No kernel change: Observe writes a fact, the
   Schema reads it.
2. **At runtime — an event log.** Give each real run an id, record each write
   as a `Fact`, store the list, and replay it through Eval later. This is the
   "live Observe" item in DESIGN Next.

### The constraint from the skill

`step` / `phase` as a kernel primitive is a red flag. So trace storage must be
a **field in the photo, written by an Observe backend** — not a new Invariant
arm and not a new kind of Eval.

### Names to search for (from memory, not looked up)

- **Ghost / auxiliary / history variables** — extra variables added only so a
  proof can talk about the past (Owicki and Gries; Abadi and Lamport).
- **Trace partitioning** (Mauborgne and Rival) — keep paths apart, keyed by a
  token that says how the path got here. This is the formal version of Tiny's
  path split.
- **Typestate** — the legal next operation depends on what happened before
  ("a file must be opened before it is read").
- Blanchet's notes, section 5.2: "The interest of using traces appears for more
  precise analyses" — properties that depend on the path, not only on the end
  state.

### Follow-up: make the trace a real thing, "photo in, photo out"?

**Asked:** can any code hook onto the trace and add logic — a step that takes a
photo and returns a photo, in the kernel?

**Short answer:** yes, and the slot for it already exists. It belongs in
Observe, not in Eval.

- "Photo in, photo out" is already in the law. DESIGN: "Observe = fold of
  updates `M = ValueCtx → ValueCtx`". In code it is `ValueCtx::put(field, fact)`
  ("This *is* `M`", `observe.rs`).
- So a trace is a list of such steps, and the photo is what you get by applying
  them in order. Today the list is thrown away as it is folded. Only `rewrite`
  looks at a step (the photo before, and the one write).
- The paper has a name for a user-written step: a **transfer function**
  (`post♯`, Blanchet 3.7).

A small shape that would do it:

```text
Step   = (field, Fact)                  -- one write. Exists today.
Trace  = [Step]                         -- today folded away, not kept
hook   : (photo before, Step) → [Fact]  -- new: extra facts to write
photo  = fold (put, then hooks) over the trace
```

Eval does not change. A hook is one more Observe backend.

**The danger.** A hook that returns a photo can lie: it can make a field Known
when it is not, and that becomes a wrong Fail. One rule keeps it safe: **a hook
may write only fields it owns** (ghost fields), or make a real field *less*
known. It may never sharpen a real field.

**What is missing before this is useful.**

- A step today is only "a write to a schema field". A call like `validate()`
  is not a step. Unfold would have to emit calls as steps too.
- A first real rule. The skill says: no law, no code.

### Design sketch: the trace as a monad, in Observe (core built; hooks not yet)

**Built:** `step.rs` has `unit` / `then` / `or` / `star`, the walker is rebuilt
on them, and `tests/step.rs` checks the laws. What is not built is a host or
consumer supplying its own step (a hook); that still waits for a first rule.

**Decided:** it lives in Observe. No Invariant arm, no new Eval.

**Unfold already is one.** `exec_expr(expr, ctx, label) -> Vec<Path>` takes one
photo and returns many (one per path), and `continue_with` chains the rest of
the block over each result with `flat_map`. That is a state monad over a list:
state for the photo, list for the path split. It is written by hand and has no
name.

Give it a name:

```text
Step   = Photo → [Photo]          -- one photo in, one photo out per path
skip   : Step                     -- change nothing
then   : Step → Step → Step       -- do a; for each result, do b
or     : Step → Step → Step       -- both, as separate paths (an `if`)
star   : Step → Step              -- skip or (body then star body)  (a loop)
```

- a write `m.kind = "hi"` is a Step (today's `put`).
- an `if` is `or` of two Steps, each starting with a test that excludes.
- **a loop is `star`** — the fixpoint from the loops note falls out of the same
  three pieces. One design answers both parked questions.
- **a hook is a Step a consumer supplies**, run after each write.

**Laws to test** (they are the monad laws, said plainly):

- `skip then a` = `a` = `a then skip`
- `(a then b) then c` = `a then (b then c)`
- `or` does not care about order

**Hook safety, by type instead of by trust.** A hook is not handed the photo to
edit. It reads the photo and the write, and returns facts for the ghost fields
it declared. The framework writes them. So a hook cannot sharpen a real field,
because it has no way to name one.

```text
hook : (&Photo, &Write) → [(GhostField, Fact)]
```

**Name to search for (from memory):** Kleene algebra with tests (Kozen) — the
algebra of `then` / `or` / `star` plus tests.

**Update (ghosts shipped, hook API still parked):** ghost fields are now
real — `GhostNs::derive(descriptor)` names a writer-derived `#` namespace,
`ctx.ghost(&ns, member, fact)` is the only door, and the message seat refuses
`#`, so a hook's output can never sharpen a real field: exactly the "safety
by type" above, landed as naming law. First real writers: the PDA step, the
COption-tag fact, and the withdraw expectation (`transition_drain.rs`). The
transition photo is `joined` (DESIGN §Observe). The **fold camera is now
built** — `experimental/conformance_solana/solana_litesvm`: the camera walks
a LiteSVM transaction sequence, re-seats a window part (`prev` = the last
good post) per step, and folds history into a summary ghost
(`…/resurrected_after_close`, the first real order/history rule — a closed
account must stay closed). The schema stayed nominal, exactly as decided; a
hook API for consumer-supplied steps is still unbuilt (the fold is the
camera's own code, which has so far been enough). Leftovers live in the
plugin's TODO: `prev2`, account metas as a part, close+revive inside one
transaction.

### Open questions for when we return

- What counts as a step: only a write to a schema field, or also a call
  (`validate()`) and a read? Calls need Unfold to emit them.
- Where does a ghost field sit in the Schema, and does it show in findings?
  (Half-answered: it is a `path_field` on the ghost key, generated beside the
  writer; findings name the `#` key.)
- Path growth: each value of a ghost field is one more path. What is the cap?
- Rust only, or can a JS host supply a hook too?
- Does the runtime event log reuse the same `Step`?
- `rewrite` already scores one step. Leave it alone, or express it as a hook
  later? (Leave it alone for now.)
- What is the first rule that needs it? No rule, no design.
- Is the ending photo plus `rewrite` already enough for that rule?
- Does a ghost field multiply the number of paths? (Each extra value of the
  token is one more path to score.)

## Do names need binders (λ / De Bruijn)? — parked, with a trigger

Discussed at length when the transition photo was designed. The division:

- **Content is named by hash** (Unison / KERI's autonomic-namespace idea):
  definitions — rule bodies, step descriptors, whole schemas — have content,
  so their true name is `sha256` of it. Shipped: `GhostNs` (writer-derived
  ghost namespaces), `defs` clash law, `SchemaData::content_id()`.
- **Position cannot be hashed**: `pre.amount` names a coordinate whose
  content is the unknown being asked about; two identical steps in a trace
  would share a hash. Coordinates stay nominal, guarded by seat laws (one
  writer, one meaning, loud clashes).
- **Binders (λ, De Bruijn, locally-nameless)** cure capture — scope that
  *nests*. A single transition has three fixed prefixes, bound once; no
  nesting, no disease. Deferred.

**Trigger to reopen:** rule authors doing position arithmetic themselves —
spliceable rule libraries whose rules reference across each other's scopes,
or fold-*expressions* with variables wanted in YAML (that is λ in disguise;
build real binders then, Lean-style: indices for scope, names as display).
Traces alone do not trigger it: the fold camera (above) keeps position
arithmetic in Observe. `joined`'s labeled parts are already the binding
structure written nominally, so binders would land as reinterpretation, not
rewrite.

---

## Can Tiny handle loops the way abstract interpretation does?

**Asked:** the paper repeats a loop until the photo stops changing (a fixpoint),
with widening to force a stop. Can Tiny do that?

**Status: built.** Unfold follows a loop as a set of paths until no new photo
appears, with a cut-off of 32 photos and then "forget". The law is in DESIGN
under "Path split"; the tests are in `conformance_lang/tests/unfold.rs`. What
follows is the reasoning that led there.

**Short answer:** yes, and for Tiny's current photo it is easier than in the
paper. Before the fix Unfold did not handle loops at all, and that was a bug in
both directions.

### What Tiny did before the fix (tested, scratch crate, not in the repo)

`unfold.rs` has no arm for `while`, `for` or `loop`. The loop falls into a
catch-all and its body is never read. Rule used: kind is `hi|bye`; a `hi` must
have a name.

| Code | Truth | Tiny says |
|---|---|---|
| `while go() { m.name = None }` after a legal `hi` | may be illegal | **Pass** |
| `while go() { m.kind = "nope" }` | may be illegal | **Pass** |
| `for _ in 0..3 { m.kind = "nope" }` | always illegal | **Pass** |
| `m.name = None; loop { m.name = Some(..); break }` | always legal | **Fail** |

The last row is the serious one: a Fail on a value that is not illegal. At
build time that is a compile error on correct code. The first three are a green
that should have been at least Undecidable.

### Three ways to fix it, cheapest first

1. **Forget what the loop writes.** After a loop, every field the body assigns
   is Unknown. No repetition needed. All four rows become Undecidable, which is
   honest. This is the paper's widening taken to the limit: jump straight to ⊤.
2. **Repeat until nothing changes (the paper's way).**
   `photo = before ⊔ body(photo)`, again and again. For Tiny today this always
   stops without widening: a field can only hold string literals that appear in
   the source, and there are finitely many of those. Widening is only needed
   once numbers get ranges (`[0,1]`, `[0,2]`, …).
3. **Unroll a few times, then forget.** Run the body up to N times as separate
   paths, then do (1). Same spirit as the existing depth 8.

### The catch: a loop makes a "may" set, and Tiny has no such thing

Tiny's `OneOf{hi, bye}` means **each member really happens** on some path, so
one illegal member is a Fail. Joining at a loop gives something weaker: the
value **may** be any of these. "The body ran zero times" is a member of that
set even when it cannot happen (`loop { … break }`, `for _ in 0..3`).

So option 2 needs a second kind of set, scored differently:

- every member legal → Pass
- every member illegal → Fail (illegal whichever one it is)
- mixed → Undecidable

Without that, option 2 reproduces the false Fail in the last row above.

### What the maths says (Blanchet section 5)

- **The true answer is a fixpoint.** The states a loop can reach are the least
  set `S` with `S = start ∪ body(S)` (5.1). Kleene: build it by going round —
  `start`, then add `body(start)`, and so on — until nothing new appears.
- **Any stable over-estimate is safe.** If one more trip round the loop adds
  nothing (`body(X) ≤ X`), then `X` covers every real run (Prop. 13 and 14).
  Option 1 is this: "Unknown" is stable, trivially. So option 1 is a legal
  widening, only the bluntest one.
- **An over-estimate can prove Pass, not Fail.** A set that is too big shows
  "every value is legal". It cannot show "this illegal value really happens" —
  unless *every* member is illegal.

**Correction to the "catch" above.** A "may" set is needed only if the paths
are *joined* at the loop. Tiny's law is path split: do not union. So the fixpoint
for Tiny is over a **set of path photos**, not over one merged photo:

```text
paths = { photo before the loop }
repeat: paths = paths ∪ body(each path)      -- until no new photo appears
```

Each member is then a path the code really has written down — the same status
an `if` branch has today. No new kind of set is needed.

**That status, tested:** `if go() { m.name = None }` gives 2 paths and a Fail on
the bad one. So does `if true { … }`, whose `else` can never run. Tiny already
treats every branch written in the code as a real path. An unrolled loop trip
is one more such path. (So the `if true` false Fail is the same family as the
loop one; it is not new.)

**So the options, re-ranked by the maths:**

- Option 2 done Tiny's way (a set of paths, to a fixpoint) is the exact answer.
  It stops by itself while fields hold only literals from the source.
- A cap on the number of paths, then option 1 for the rest, is the widening
  that guarantees it stops.
- Option 1 alone is correct, and throws away the most.

### Found while building it

- **A test overwrote the photo instead of narrowing it.** `m.kind = "bye"; if
  m.kind == "hi" { … }` ran the `then` branch with kind set to hi. Fixed: a
  branch whose test cannot hold is not a path.
- **A block's last line was read as the fn's return.** A missing semicolon
  inside an `if` flipped a correct program from Pass to Fail. Fixed.

### Still open

- "Zero trips" is a path for `for` and `while` (decided by analogy with `if
  go()`; not confirmed with you). For `for _ in 0..3` it is a path that cannot
  run — the loop's `if true`.
- Was a fixpoint needed, or would option 1 have been enough? How often does real code assign a Schema
  field inside a loop at all?
- Should the "may" set be a new photo arm, or can it be Unknown plus `excluded`?
- `loop` runs at least once; `while` and `for` may run zero times. Is knowing
  that worth the code?
- Blanchet section 5.5 (order of solving) only matters for speed. Skip it.

## Why is γ enough? Why is α not needed?

**Status: built.** The γ table is in DESIGN under "Facts", and
`conformance_lang/tests/gamma.rs` checks every Eval rule against it by opening
every box (2,700 photos). Two things it found are at the end of this section.

**Asked:** Blanchet section 7 says you can work with γ alone. Why can Tiny skip α?

### What each one answers

- **γ (gamma):** "which real values does this photo stand for?"
- **α (alpha):** "what is the *best* photo for this set of real values?"

### What each one is for

| You want to… | Needs |
|---|---|
| say a photo is **correct** (the real value is inside γ of the photo) | γ |
| prove an Eval rule is **never wrong** | γ |
| **derive** the analysis by formula (`f♯ = α ∘ f ∘ γ`) | α |
| prove the analysis is the **most precise possible** | α |

Tiny wants the first two rows. A person writes Unfold by hand, so nothing is
derived by formula. And Tiny's law is "never wrong", not "as sharp as can be".
The paper says the same in 7.2: with γ only, "we cannot systematically compute
the analysis, but we can prove the correctness of an analysis."

I have not checked whether a best photo always exists in Tiny. The point is
that Tiny does not need one.

### γ for Tiny, one line per photo (from reading `check.rs`)

| Photo | Stands for |
|---|---|
| `Known(a)` | exactly `a` |
| `OneOf{…}` | one of these strings — and each one really happens on some path |
| `Unknown` | some value that is there, any value |
| `Absent` | not there |
| no key (unobserved) | anything at all, including not there |
| `Array` | a list, item by item |
| `Record` | a record whose *seen* fields match; other fields may exist |
| `Whole` | a record whose fields match, and there are no others |

**Update:** the `OneOf` row is gone. A test that names several values now
splits the path, one photo per value (DESIGN, "Path split"), so no photo holds
"one of these" and no reader has to unpack one.

### The two duties this gives every Eval rule

- It says **Pass** → every value in γ(photo) is legal.
- It says **Fail** → no value in γ(photo) is legal. (For `OneOf`: some member
  that really happens is illegal.)
- Otherwise it must say Undecidable.

Writing this table into DESIGN, and checking each arm of `check.rs` against it,
is the whole "middle level" of formality.

### Where a little α does help

For **one** real value, α is trivial: the photo of a whole value. The host's
`value` form already is that. A test can then *blur* it (replace parts with
Unknown) and check the answer never flips. That is the "learning more never
changes a verdict" property, and it needs blurring, not a general α.

### What the check found

- **In Eval.** `any(one_of(hi), one_of(bye))` on a `{hi, bye}` photo said Fail,
  though each path is legal. `any` scored each half against the whole set.
  Fixed: the field being scored is split into paths before any rule reads it.
- **In the photo.** A write the walk could not read was labelled `Unknown`,
  which means "is there". `m.name = lookup()` (an `Option`) and
  `Msg::default()` therefore failed an `absent` rule. Fixed: such a write gets
  no label (`Fact::Unobserved`); `Unknown` is kept for `Some(f())` and the like.

## Why is a type a photo?

**Asked:** Blanchet section 8.2, "types as abstract interpretation". Why is
`String` a photo?

### Because both are a name for a set of values

A photo is a description that stands for the values something could be. A type
is exactly that, only coarser:

| Type | Stands for |
|---|---|
| `bool` | `true`, `false` |
| `u8` | 0 to 255 |
| `String` | every string |
| `Option<String>` | not there, or any string |

So γ(`String`) = all strings. It is the same row as `Unknown`, restricted to
strings.

### And a type checker is an analysis

- It runs **without executing** the program.
- It has one rule per operation (`int + int` gives `int`) — that is computing
  on photos, Blanchet 3.7.
- It is **sound**: if it accepts, there is no type error at runtime.
- It is **not complete**: it rejects some programs that would have run fine.
  Its "maybe" is a rejection.

TypeScript shows the lattice openly: `"hi"` ≤ `"hi" | "bye"` ≤ `string` ≤
`unknown`, with `never` at the bottom. After `if (x === "hi")` the type gets
sharper inside the branch — the same move as Tiny's `excluded`. (TypeScript
calls that "narrowing"; the paper uses that word for something else.)

### What is different

A type is fixed for a variable everywhere. A photo is per place and per path:
"what is known about `kind` *here*".

### Why this matters for Tiny

Three things are all "a set of values", at three sharpnesses:

```text
type     String                       -- from rustc, free
schema   one_of ["hi", "bye"]         -- the legal region
photo    Known "hi"                   -- what this site wrote
```

- DESIGN already uses this: **lift** takes the Rust type as the starting
  region (`lift(Option<T>) = Absent ∨ lift(T)`).
- A rule that a type can hold needs no Tiny at all. `kind: String` with
  `one_of(hi, bye)` could be `enum Kind { Hi, Bye }`, and rustc checks it.
  That is "parse, don't validate".
- So Tiny is for the rules a type cannot hold: `when` across fields, wire
  layout, and domains that come from a spec document.

### Open question for when we return

- For a given use, which Schema rules could move into Rust types, and
  which truly need Tiny?

## Unfold skips what it cannot read

**Status: built.** The five shapes are forgotten on, and the two that were
left open are now handled by the call rule in DESIGN ("A call the walk does
not follow"): follow it in any file of the crate, else the author's
`#[reads]` / `#[writes]`, else the signature, else forget.

The loop bug had a root: when the walker met a statement it did not understand,
it **skipped** it and kept the old photo. The honest move is to **forget** —
remove the label of whatever the statement could have written. The law is in
DESIGN under "Path split": "What the walk cannot read, it forgets."

### Fixed

| Shape | Before | Now |
|---|---|---|
| `match x { 1 => { m.name = None; } _ => {} }` | Pass | walked arm by arm: Fail |
| `let f = \|m: &mut Msg\| m.name = None; f(&mut m);` | Pass | can't tell |
| `clear(&mut m);` (helper not in the file) | Pass | can't tell (every field) |
| `m.name.take();` | Pass | can't tell (`name`) |
| `run!({ m.name = None; });` | Pass | can't tell (`name`) |

A read still forgets nothing: `log(&m)`, `println!("{}", m.kind)`,
`m.kind.clone()`, `if m.name.is_some()`.

### Were open, now handled (they passed silently before)

| Shape | Why it was left |
|---|---|
| `m.clear_name();` — a method on the subject, not in the file | its name cannot say whether it writes; `m.validate()` looks the same |
| `m = strip(m);` — takes the subject, hands one back | same as `Ok(m)` to the walker |
| `let m = m.without_name();` — builder style | same |
| `strip(m)` as the fn's last line | same |

Forgetting on all of these is correct, and would turn many decided answers into
"can't tell" in real code: every out-of-file method on the message would
wipe the photo.

### Still open

- How many calls on a Schema value in real code go outside the crate?
  Those are forgotten on, and nobody can annotate them. Not measured yet.
- `&self` is taken to not write. A message type with a `Cell` or `RefCell`
  inside breaks that, and must say so with `#[writes]`.
