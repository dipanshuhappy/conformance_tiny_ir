# Design

Schema = **legal region of state**. Observe fills a `ValueCtx`. Eval scores it.

```text
source  --Observe-->  ValueCtx  --Eval(Schema, photo)-->  Pass | Fail | Undecidable
assign  --Observe-->  (pre, write)  --Eval(Rewrite, pre, write)-->  …   // only if `rewrite`
```

Not a `{ }` / `fn -> T` hunt. Not Lean. Not a per-field helper catalogue as the product.

---

## Law

**Schema · Field · Locator · Invariant · Predicate · Compose · Eval**

| | |
|---|---|
| Schema | Allowed tuples (`Msg`, a fixed-width record, …). Its fields, and optionally `rest`: the rule for every name it does not list |
| Field + Locator | Coordinate; Path / Wire / Tag on the *message*, not the Rust name |
| Invariant | A **refine** on a slot (see below). Today’s arms are values of that type. |
| Predicate | Gates `when` (`kind == "hi"`, `cancel ∈ {09,10}`, And of those) |
| Eval | `eval_schema` — one photo ⊆ region. `eval_rewrite` — only when `rewrite` names a write: P on **pre**, I on **write** |

Sugar (`#[enum_]`, `#[required_if]`, `#[refine]`, `#[unique]`, `#[when]`, `#[leaf]`) only **writes** the Schema. Lift walks a Schema struct by default; `#[leaf]` opts out.

Toy: `kind ∈ {hi,bye}`; `kind=hi ⇒ name defined`. Illegal: hi + name **Absent**. Unobserved is not Absent.

---

## Refine

A refine is a **filter**, not a map and not a pipe.

```text
type Score      = Pass | Fail | Undecidable
type Refine a   = a → Score
refine, all     : Refine a → Refine a → Refine a     -- And
```

Answers combine by one law, and it reads no order: a **Fail is a Fail wherever it stands**; failing that, one Undecidable leaves the whole Undecidable; only all-Pass is Pass. So `all(A, B)` is `all(B, A)`, and a rule that cannot decide never hides a Known-illegal value the next rule sees. The paths of a `when` combine the same way. A predicate is three-valued by the same reading: one `false` settles an `and`, one `true` settles an `or`, on whichever side the unread part stands.

`a` is whatever **lift** said the slot is — not only `String`.

```text
lift(String)         →  Refine String
lift(Option<T>)      →  Refine (Absent | T)
lift(Vec<T>)         →  Refine [T]              -- each element: Refine T
lift(Single|Multiple)→  Refine (String | [T])
lift(struct S)       →  Refine (photo of S)
defined, absent      →  Refine AbsVal           -- present / missing
```

String values of that type (`one_of`, domain `eci` / `uuid`) are the common case. Tiny_ir does not grow an arm per name.

```text
one_of xs s           =  s ∈ xs                 -- Refine String (data)
refine (|x|)          =  check x                -- Refine a; lift picks a
matches p             =  refine (full_match p)  -- generic string sugar; compiled once
uuid / eci            =  matches(data) or refine (|s|) -- names stay outside the kernel
all                   =  And of two refines
Single                =  Refine (this ctor)     -- not a list
```

`refine(|x| bool)` is sugar for the refines that **cannot** be Undecidable —
the check is total on a Known value, and `apply` has already ruled out Unknown /
Absent / unobserved before it runs. `refine_score(|x| Score)` is the law's own
form, for a refine that may fail to decide on its own (a host out of reach).

`s : String` only when the refine is `Refine String`. `apply` unwraps the photo **as `a`**:

```text
apply r (Known s)   = r s          -- Refine String
apply r Array(xs)   = each r       -- Refine [T] / Multiple; unique on Known children
apply r Absent      = …            -- Refine (Absent | T)
apply _ missing     = Undecidable
apply _ Unknown     = Undecidable
```

**A scalar has a kind.** `Known` holds an atom: a string, a number, a boolean, or null. `5` is not the `"5"` that spells it. `one_of` is a set of strings, so a number is never in it; a `Refine str` handed a number is a Fail, because it is Known and it is not a string. `a` picks the read: `str` / `f64` / `bool` read one scalar, and each scalar of a list.

**Whole.** A record photo is an **observation**: a name that is not in it was *not looked at*. That is the right default for a walk over code — and it is why a validator may not be run on it, since it would Fail what was merely unseen. A record seen **whole** is the other case: the value itself was in hand, so a name that is not in it is Absent and nothing is unobserved. `Refine Value` reads a whole Known value at once — a list is one value there, not each of its items:

```text
apply r v           = r (value of v)   -- Refine Value: whole, and Known all the way down
apply _ v           = Undecidable      -- a hole anywhere: Unknown, or a record not seen whole
apply _ Absent      = Fail
```

This is `lift(struct S) → Refine (photo of S)`. A whole-record validator is one `Refine` — the coarsest legal region, not a special case, and no arm was added for it.

`#[enum_]` writes `one_of`. `#[refine(path)]` writes `path()`. `#[refine(|x|)]` is the same refine on this slot. A 2.2 auth `Single` is `Refine` of that constructor. Same inhabitant scored twice is `all`, not a pipe.

**Map / filter / fold:** the transition `f` is map (`σ → σ'`). Observe is fold (photo). Refine / `when` / Eval are filter. `rewrite` is a filter on **one write**, not a refine and not the map.

**Domain refines:** `fn eci() -> Refine<str>`. `#[refine(eci)]` is `let r: Refine<str> = eci()` (lift after Option peel) then **erase** to `Invariant` on the Schema. This slot only = `#[refine(|x|)]`, same type. Expand-time `compile_error!` only `apply`s **data** (`one_of`, `defined`, …). A domain check is runtime Eval.

**Regex sugar:** `matches(pattern)` compiles `pattern` once when Schema is built and returns `Refine<str>`. Matching is against the whole string. An invalid pattern is a Schema-construction error; it never becomes `Fail`. YAML `matches:` lowers here, and so does the derive's `#[matches("…")]`. This is sugar, not an `Invariant` arm.

A pattern is **data**, so it is the one refine that crosses into the expand-time check: `#[matches("[0-9]{16}")]` is scored by `cargo build` on a Known string, where a `#[refine(|s| …)]` closure stays runtime-only — the macro can read a closure but cannot run it. A rule that must hold at build time is therefore written as a pattern where one can say it.

**Data words.** `matches` is one of a family: a rule that is *written* as data and *built* into a refine when the Schema is. None is an `Invariant` arm.

```text
is kind            =  exactly one scalar of this kind   -- string · number · integer · boolean · null
in [a, …]          =  exactly one scalar, equal to one  -- `one_of` for values that are not all strings
range {gt ge lt le}=  one number inside these bounds
multipleOf n       =  one number, a whole number of n   -- n whole; anything else is a build error
length {min max}   =  code points of a string, or items of a list
```

`is` / `in` / `range` read `Refine Atom`: exactly one scalar, so a list of them is not one. `length` reads the label itself, because how long a list is does not depend on what its items are. An integer is a number a JS number holds exactly. A word that cannot mean what it says (`multipleOf 0.1`: is 0.3 three steps?) is refused when the Schema is built, like a bad pattern — it is never built into a rule that guesses.

**Each.** `each(R)` is `lift(Vec<T>) → each element: Refine T`, as an arm: a list, and `R` on every item. An item is scored as its own slot — named by its place (`tags[2]`), with the fields beside the list still in view for a `when`. Items combine like any "all of". `nested` already walks each record of a list and names the member that is wrong; `each(shape(record))` is what says an item is one record and not a list of them. `each_from(n, R)` is the same from place `n` on: the items after a tuple's listed places.

**Item.** `item(i, R)` is the same slot, for one place: a list, and `R` on the item at `i`. A place past the end of the list is Absent — so a required place fails there, and `any(R, absent)` does not. A tuple is `item` for each place and a `length`.

**Any.** When nothing fits, `any` says why for each option (`fits none of 2 options: (1) …; (2) …`). "Or not there" is not said of a value that is there, so `or_absent` still reads as its one rule.

**One.** `one` is the third way to compose, beside `all` and `any`: **exactly one** option fits. Two that fit is a Fail whatever the rest say. An option that cannot be decided might be the second that fits, or the only one — so with fewer than two fitting, it leaves the whole undecided.

**A rule by name.** A tree is a node whose kids are trees: the rule has to mention itself. `Rule::named("Tree")` makes the name first; its body is bound after, so the body can `use` the name. Scoring ends when the value does, because each use goes one level into it. A rule that never reaches the value (`X = use X`) is cut off 64 deep and is Undecidable — not a pass, not a fail, not a crash. A name has no expand-time quote: like `nested`, it is scored at runtime.

**Cmp.** One arm compares a slot to another place in the same photo, named by a dotted path; the operator is data (`eq_field` · `le_field` · `lt_field` · `ge_field` · `gt_field`), not five arms. `eq_field` holds the slot equal: Both sides resolve alike: the longest flat key that matches, then down through records — a `Whole` without the member surely lacks it, an observed `Record` without it was not looked at, and a scalar has no members at all. Pass only when the two sides are equal; Absent equals Absent; a hole on either side is Undecidable. This is the joined photo: `accounts.escrow.maker == accounts.maker.pubkey` is one invariant, not a second checker.

The ordered four are about **numbers and nothing else**: as text "11" < "3", which is exactly the wrong verdict the kinds law forbids. A Known side that is not a number — a string, a boolean, nothing at all — has no place in an order, and that is a Fail, not a shrug; holes stay Undecidable. So a camera that decodes an integer that enters an order must say so: `Fact::Num` states a number, where `Fact::Lit` states its digits.

**Rest.** A Schema lists names; `rest` is the rule for every name it does not list. `rest: [absent]` is "there are no others"; `rest: [is number]` with no fields is a record of numbers; no `rest` leaves other names nobody's business. On a photo that was not seen whole, a name that is seen and illegal is a Fail already — and none seen is not "there are none", so it is Undecidable, never a pass.

Not in the kernel: `shape` as `#`, `#[len]` as UUID (wire), rustc `typeof` as *P*.

---

## Frontend

**One alias names one rule.** `defs` is held as written, duplicates included:
the same body twice is the same rule; two bodies under one alias are a
`RuleClash` — inside one `defs` or across nesting alike, never a silent
shadow. And a schema's true name is its content: `SchemaData::content_id()`
is `sha256:` of the canonical serialization (aliases sorted), so a report
can cite exactly the law it ran under.

A **frontend** writes a Schema from data. `#[derive(Schema)]` is one; a
generated YAML spec is another; a runtime schema library would be a third. A frontend
is not a checker — it produces the one `Schema` that Eval already scores.

Only `Refine` is not data. It is a live `a → Score`, so it crosses no language
boundary — the same wall `quote_inv` hits at expand time. `InvData` is
`Invariant` with that one arm replaced by two that **are** data:

```text
Matches(pattern)  →  the frontend builds the refine   -- pattern is data; no host
Refine(name)      →  the consumer resolves the name   -- Refines table, at build
```

`Locator` · `Predicate` · `WireMeta` · `Form` already are data. They are reused,
not mirrored. `Nested` recurses and a `rewrite`'s `then` resolves on the same
pass — a name is resolved wherever it sits.

The name never enters the Schema. `SchemaData::build(&Refines)` resolves it, and
an unresolved name is a **Schema-construction error** — the same class as an
invalid `matches` pattern, never a `Fail`. Not a dropped invariant: a dropped
invariant is a Schema that is green and *cannot go red*.

A rule's name is data too. `defs` names rules — for this schema and the ones
nested in it — and `use` is one of them by name. Every name exists before any
body is lowered, so a body may use itself or a rule defined after it. `use` of a
name nobody defined is the same construction error.

Capability is how much of a source lowers, not a second kernel:

| A source that gives… | Lands as | Scored |
|---|---|---|
| quotable data (`one_of`, `defined`, `shape`, `at`/`width`, `when`, …) | those arms | expand-time driver **and** Eval |
| a pattern | `Matches` → `Refine str` | runtime Eval |
| a domain name | `Refines` lookup → that `Refine a` | runtime Eval |
| only a validator | one `Refine Value` on the record photo | runtime Eval, on a **whole** value |

The last rung needs no new arm — it is the coarsest legal region, not a special
case. It is also what makes a frontend **total**: whatever a source cannot give
as data, it can still give as a validator. So a rule is never dropped for want
of a data form; it only lands lower on this table. The rungs differ in what a
*partial* photo can decide. Data arms score what was seen. A validator needs
the whole value, and is Undecidable until it has one.

`Refines` is the consumer's table; this crate still owns no `uuid` / `eci`.

### Host

A **host** is a frontend in another language. Its named refines resolve to a
*handle*, not to a value: the Schema holds an `id`, and the host's own callables
live only for the span of one Eval. So the Schema stays `Send + Sync` and
cacheable, patterns compile once, and no foreign value is ever stored in it.
That is the whole reason the boundary needs no `unsafe`.

Across that boundary the contract is `Known a → bool`, because `apply` decides
Unknown / Absent / unobserved before the host is ever called. The host says
which `a` when it promises a name: a string (called for one string, and for
each string of a list), or the whole value at that field (called once). A host
is never shown part of a value.

One rule sorts every other case: **what depends on this value is a Score; what
is wrong with the caller's wiring throws.** Wiring is not a fact about the
photo, so it may not become Undecidable — that would score green on a Schema
that could never have gone red, which is the unknown-name hole moved from build
time to Eval.

| At the boundary | Depends on the value? | Result |
|---|---|---|
| a cited name with no implementation, or no impls at all | no | throw |
| an implementation that is not callable | no | throw |
| a photo in the wrong shape | no | throw |
| the host threw for this value | yes | Undecidable |
| the host answered `{ undecidable: "why" }` | yes | Undecidable, with its reason |
| the host answered anything else that is not a boolean | yes | Undecidable |
| the host answered `false` | yes | Fail |
| the host answered `{ fail: "why" }` | yes | Fail, with its reason |

A refine is `a → Score`, and a Score carries its reason; `true` / `false`
is the sugar for a host that has none to give. `{ fail }` and `{ undecidable }`
are read only when the object has exactly one of the two keys and its reason is
a string that says something — a malformed answer is still not a Fail.

Coercing that non-boolean is exactly how Unknown becomes Fail. Refuse it. The
promise is checked both ways: a name the Schema cites but the host did not
promise fails the build; a name the host promised but did not supply fails the
Eval.

Unknown is a fact about the **observation**, not a value, so it stays out of
the value tree — no in-tree marker can avoid colliding with a real key:

```json
{ "values": { "kind": "hi", "name": null }, "unknown": ["session", "report.code"] }
```

In `values` a **missing key** is unobserved and `null` is Absent. `unknown`
lists paths; a nested path creates its parent Record, because the write was
observed. A path in both is an error, not last-write-wins. An array element
cannot be marked Unknown from JSON — mark the array, or a field of a record
inside it.

A host that holds the value itself says so, with `value` in place of `values`:

```json
{ "value": { "kind": "hi", "note": null }, "unknown": ["at"] }
```

The two differ in exactly two readings. In `value` every record is **whole**:
a missing key is Absent, since there is nothing left to look at — so `null` is
free to be the value null. `unknown` still lists what the host could not hand
over (a `Date`, a `NaN`): a hole is named, never guessed at. A photo is one or
the other; both keys together is an error.

The kernel reads this contract itself: `ValueCtx::from_json` (feature
`serde`) is the one home of the law, and the napi host delegates to it — the
same shapes, the same errors, one place to be wrong.

The host table is a stack. It is lent out of its cell while the host runs, so a
refine that calls Eval again installs its own table and hands the outer one
back.

`conformance_napi` is one host. It is a consumer — not a second checker and
not a kernel arm.

### Zod

`conformance_zod` is a frontend whose source is a Zod schema. It holds two
rules, and Zod itself is the judge of both.

**Never lose a rule.** A Zod node with no data form is handed back to Zod as a
named `Refine Value` — the last rung of the table. So every Zod schema is a
Tiny schema; what varies is how much of it Tiny can read.

**Never tighten a rule.** A data arm is only ever something the node already
implies, and Zod stays in the conjunction unless the arms say *exactly* what
the node says. A string, number, boolean or null is `is`; an enum is `one_of`,
or `in` when a value is not a string; a bound or a length is `range` /
`length`; "or null" is `any(I, is null)`; an object is `shape(record) ∧
nested`, with `rest` when it is strict or has a catchall; a record with any
string for its names is a Schema with no fields and a `rest`; a list is
`shape(array) ∧ each`; a tuple is `item` for each place, then a `length` or
`each_from` for what follows; a union is `any` of its options and `z.xor` is
`one`; a discriminated union is `when` on its tag.

A record whose names come from an enum is a strict object in disguise: one
field for each name, there unless Zod says it may be left out, and
`rest: [absent]`. `partialRecord` is the same with every name optional.

A discriminated union is read alone when each option is its fields and nothing
more. The tag picks one option, so `when` on the tag says all of it. An option
that is strict, or carries a check of its own, says more than its fields; then
Zod stays beside the `when`.

A schema that contains itself — by a getter, or by `z.lazy` — is a rule used by
name. The second time the walk meets a node it is still inside, it writes `use`
and gives that node a place in `defs`. A getter that builds a new schema on every
call has no node to meet again; the walk follows it 32 deep and asks Zod for the
rest.

A name may be missing exactly where Zod marks the child `optional` or
`defaulted` — which is **not** "takes `undefined`". `z.any()` takes `undefined`
and its key still has to be there; so does a place at the end of a tuple. Only
the value itself, which has no key, is asked the other question: no value at
all is `undefined`.

What looks alike and is not is told apart, or left with Zod. `z.xor` is "exactly
one option", so it is `one` and not `any`. A record with enum keys asks for every
key, so it is fields and not `rest`. A strict object rejects a `__proto__` key
that a record skips, so an object with that key is a hole.

A node's checks are read in the order Zod runs them, **up to the first one this
frontend cannot read**. A check may change the value (`.trim()`), and every
check after it sees the changed one — so `.trim().max(3)` is not `length`, and
`.max(3).trim()` is.

Zod's meaning is the law here, not arithmetic. Zod counts a string's length in
code points. Zod decides `multipleOf` with a tolerance that grows with the
number, so past about 1e15 every number is "a multiple of 5"; Tiny's
`multipleOf` is exact, so that check is asked of Zod and never read.

A JS pattern is not a Rust pattern. The two read most patterns alike and differ
where nothing warns you, so `pattern.mjs` rewrites each piece into something
that says one thing in Rust, and a pattern with a piece it cannot rewrite is not
translated at all — it is asked of Zod, never approximated.

| In JS | In Rust it would be | Written as |
|---|---|---|
| `\d` `\w` `\s` — ASCII, and a fixed list of spaces | every Unicode digit, letter, space | the explicit class |
| `/i` — ASCII letters | Unicode folding (`k` takes the Kelvin sign) | both cases of each ASCII letter |
| `.test()` — a match anywhere | `matches` is the whole string | `.*` on both sides, unless `^…$` already spans it |
| `.` `[^a]` `\D` without `u` — one UTF-16 unit, so half of "😀" | one code point | **not translated**; with `u` they are |
| look-ahead, back-reference, `\b`, `\p{…}`, the `m` `s` `g` `y` flags | absent, or another meaning | **not translated** |

A format is read where its pattern is the whole rule: email, uuid, guid, ipv4,
cidrv4, e164, mac, the ISO date, time and datetime, and the id formats. Zod's
url, ipv6, cidrv6, base64 and jwt run code as well, and a custom format may
call itself anything — so a format is known by its class, never by its name.
`startsWith`, `endsWith` and `includes` are the string, quoted; `lowercase` and
`uppercase` are "no letter of the other case anywhere", which is the same
sentence about units and about code points.

The test for this is a fuzz: each translated pattern against the JS pattern,
and each format against Zod, on strings built from the characters the two
languages disagree about.

A value is photographed only if the photo can be handed back unchanged. A
`Date`, `NaN`, a key holding `undefined`, half a surrogate pair, an object with
no prototype, a symbol key, a key named `__proto__`: each is a hole, named in
`unseen`, never guessed at.

**Two sides.** Zod checks a value and may change it: a default fills it in, a
coercion converts it, a transform runs code, `.trim()` rewrites it, a plain
object drops the names it does not list. So a Zod schema stands for two
regions, and `fromZod(schema, { io })` writes one of them.

| | going in (`io: 'input'`, the default) | coming out (`io: 'output'`) |
|---|---|---|
| `.default()` / `.prefault()` | may be missing — if the default passes | always there; the inner rule |
| `.catch()` | anything | the inner value or the catch's: not checked |
| `.transform(f)` | the schema before it, and Zod runs `f` | whatever `f` returns: nothing to check |
| `.pipe(b)` | both, when the first changes nothing; else the first, and Zod | `b` |
| `z.coerce.number()` | what JS's `Number()` converts: Zod runs it | a number |
| `.trim().max(3)` | `max` is about the untrimmed value: not read | `max(3)`, on the trimmed value |
| `z.object({…})` | other names are free | no other names |
| `z.intersection(a, b)` | both | both, and neither alone says "no other names" |

Coming out, Zod cannot stand in: it checks inputs, not outputs. So a part that
changes the value and has no data form is reported `part not checked`, never
asked. The test holds the output side to the one law it can be held to: a
value Zod hands back is never failed.

**Observe, run by Zod.** When Tiny runs from JavaScript, JavaScript is there to
run. `observeOutput(seen, unknown)` is an Observe step: each part Zod would
change and that is fully known is run through Zod, and what it hands back is
the output photo; a default known to be absent is filled in; what is not
known stays not known. A part Zod changes and rejects has no output and is
left unobserved — the input side is where it fails. A part Zod does not
change passes through as it was seen. On a value seen whole, the step gives
what Zod gives. From Rust alone there is no JavaScript, so a transform or a
coercion is not run there.

For the value itself, which has no key, no value at all is `undefined`, and
that is asked of Zod once, when the Schema is written; it becomes `any(I,
absent)`. A key is the other question, above: Zod's own word on whether it may
be missing.

`report` has one line per node: `data`, `data + zod` or `zod`, and for the last
two, why. Nothing is dropped without a line. A rule left with Zod fails with
what Zod says — its own message, and where inside the value (`Zod: at bb:
Invalid input: expected number, received string`) — handed over as `{ fail }`.

The test is an oracle. For every schema and value, Zod is asked the same
question, and three things must hold: a Fail is a value Zod rejects; no
finding at all is a value Zod accepts; and Undecidable with no Fail is always a
part of the value Tiny could not hold, named in `unseen`.

---

## Lift · dependence

A slot **is** a Schema. Rust type gives the default region (`lift`). `when(P, S)` narrows it. `P` reads the **same** photo (any name). Nested Schema = those names under a path. Not a second checker. `shape(scalar|array|record)` is how the photo is stored — not `#`. `nested` walks a record and each record of a list; `shape(record)` is what says "one record, not a list of them".

```text
lift(String)                       = Single              -- one string
lift(Option<T>)                    = Absent ∨ lift(T)
lift(Vec<T>)                       = Multiple            -- list of lift(T)
lift(Single(T) | Multiple(Vec<T>)) = Single ∨ Multiple
lift(struct with Schema)           = that Schema
```

`cancel: Option<String>` → `Absent | Single` (never a list).  
A versioned field's photo is **form + code set**, not the Rust sum: on an old protocol version `shape(scalar) && one_of(the old set)`; on the new one `shape(array) && one_of(full)`. `P` is the version field, not rustc `typeof` and not `Single` vs `Multiple`. `take().map(for_version)` may stay Unknown; rewrite is the map; live / fingers fill the photo.

`#[enum_]` / `#[refine(path)]` / `#[refine(|x|)]` are `Refine a` on `Single` (and each of `Multiple`). Today `a` is String. `#[len]` is wire width, not a string refine.

```text
each path of f  →  σ'                 -- Unfold
walk Schema on σ'  →  Pass|Fail|…     -- Eval; when / nested = deeper walk
```

Rewrite stays the other clock (`P` on pre, `I` on the write). A paired message is the same photo under its own prefix (`req.*`) when the pair exists — not a field of the reply.

Tiling (when `schema.width` is set): overlap / past-end Fail. Holes are padding.

---

## Facts

A photo is built from **one pair of primitives** (`Slot` and `Partial`), with one word — `Unseen` — at two levels:

```text
Slot (is anything here?)
  Unseen { except }     not looked at yet — anything not in `except`, including Absent
  Absent                looked: nothing here
  Present(Partial)      looked: something here

Partial (what is here?)
  Unseen { except }     here, value not seen — any value not in `except`, never Absent
  Scalar(Atom)          "hi", 5, true, null
  List([Slot])          a list, item by item
  Object(fields, others)
                        a record: `others: Unseen` is open; `others: Absent` is closed (whole)
```

(In Scott's domain order, `Unseen` is `⊥`, `Absent` is `Nothing`, and `Present` is `Just`, paired with `except` sets so negative branch knowledge sits inside the same order.)

**Information order (`x ⊑ y` — `y` knows at least as much as `x`):**
- `Unseen(A) ⊑ Unseen(B)` and `Partial::Unseen(A) ⊑ Partial::Unseen(B)` when `A ⊆ B`.
- `Unseen(A) ⊑ Absent`, and `Unseen(A) ⊑ Present(p)` when `Partial::Unseen(A) ⊑ p`.
- `Partial::Unseen(A) ⊑ Scalar(s)` when `s` is not a string in `A`, and `⊑` any `List` or `Object`.
- Lists compare item by item at the same length; Objects compare field by field (a missing key reads as `others`) with `Others::Unseen ⊑ Others::Absent`.

**γ** is every hole-free full value `v` with `photo ⊑ v`: replace every `Unseen { except }` with any real thing not in `except`. This gives Eval two laws and Observe one:

- **Right on full values:** on a photo with no `Unseen` (and `others: Absent`), any verdict Eval gives is the true answer.
- **Monotone:** if `x ⊑ y`, then `Eval(x) ⊑ Eval(y)` — learning more turns `Undecidable` into `Pass` or `Fail`, and **never** flips `Pass` ↔ `Fail` or goes backwards to `Undecidable`. A predicate comparing a slot to a string (`==` / `in`) therefore answers `false` for any value that is surely not that string — including numbers, booleans, null, `Absent`, lists, and objects.
- **Observe is sound:** `photo ⊑ real value`.

"Fail only Known-illegal", "Unknown ≠ Fail", and "Unobserved ≠ Absent" all follow from these laws: `Slot::Unseen` and `Slot::Absent` are different points, and `Slot::Present(Partial::Unseen)` sits above `Slot::Unseen` — a write that may have written `None` stays `Slot::Unseen` (`Fact::Unobserved`), while `Some(f())` or a `format!` is `Slot::Present(Partial::Unseen)` (so `absent` fails it, while `defined` stays Undecidable rather than turning an unread `"unknown"` slot into a pass). To forget a field is to drop it to `Slot::Unseen` (moving down the order is always safe).

`tests/gamma.rs` holds Eval to both laws by generating full values (including lists and objects) and blurring them into every `photo ⊑ v`: checking that full values decide and blurred photos are monotone.

“Can be wrong” is runtime Observe / tests.

---

## Observe

Observe = **fold of updates** `M = ValueCtx → ValueCtx` (last write wins):

`.put(Fact)` · `.lit` · `.absent` · `.with_wire` · `.unknown` · `.forget` · `.exclude`

Last write wins: `.exclude` adds to the slot's `except` set (on `Unseen`), and any later write to that slot replaces it cleanly — no side map needed. That is the ending picture. Without `rewrite` there is no old/new — `when` / `required_if` see that one photo. `#[when(P, rewrite I)]` is what opens the pair: P on **pre**, I on the write, scored **at the `=`**.

**A transition is one photo.** `joined([("pre", a), ("data", d), ("post", b)])`
seats named parts as the members of one `ValueCtx`; there is no transition
clock. All readers resolve alike — a comparison, a predicate, the scored slot
and a nested walk reach `pre.state` through the part the same way — so the
state machine (`when(pre.state == "Open", one_of(Cancelled))` on `post.state`),
the frozen field (`eq_field("pre.owner")`) and the nested account check are
the existing arms, scored by the same Eval. A part photographed whole seats
`Others::Absent`; an observation seats `Others::Unseen`; the joined photo is itself an
observation, so an unseated name — a ghost not yet written — stays open.
Unfold's `when(P, rewrite I)` is the micro case of the same shape, at one
`=`, with unprefixed pre.

**A computed fact is a ghost.** What a step derives about a photo (a PDA
address, the expected balance after a withdraw) is not a message field: it is
written by `ctx.ghost(&ns, member, fact)` under a namespace derived from the
writer — `GhostNs::derive(descriptor)`, keys `#<hash>/<member>` — and read by
ordinary rules (`eq_field(&ns.key("amount"))`). The step computes on the
trusted side and writes only what it could read; Eval only compares; a step
that cannot read writes nothing and the rule stays open. Arithmetic
(`post.amount = pre.amount − data.amount`) lives here, never in Eval.

**Names are law at the seat.** A place has one writer and a path has one
meaning: `joined` refuses a duplicate or dotted part name; `from_json`
refuses a flat dotted key beside its prefix key, and refuses `#` anywhere —
a message cannot spell a ghost. A clash is wiring, and wiring throws;
nothing is resolved by precedence.

Sequential wire construction is a composable Observe fragment. `empty` has
extent zero; `emit(field, n)` has extent `n`; `a <> b` shifts `b` by `a`'s
extent and adds the extents. Seating the finished fragment at an origin emits
the existing absolute `.with_wire` updates. This is associative, so a callee can
be summarized before its caller places it. It is Observe geometry, not a new
Invariant and not a stack language. Branches keep separate fragments and are
evaluated separately.

`observe(schema, read)` folds `schema.fields`. `read` uses **locators**; Eval still names Schema fields. `M` does not depend on Schema.

**Observe, composed — `Outcome` (3-valued Game / MTS).** A step takes one photo and returns an `Outcome<S>` (`step.rs`):

```text
Empty            dead branch, or a loop with no exit
Leaf(S)          one finished photo
Must([Outcome])  solid fork (Opponent): a branch on a Schema field (`if m.kind == "hi"`)
May([Outcome])   dashed fork (Hidden): an unread branch (`if go()`, `while go()`, unread `match`)
```

Three combinators put steps together:

```text
unit      change nothing: `Leaf(s)`
then      each `Leaf` that goes on is run through the next step; one that returned or jumped stays
must/may  keep branches apart without unioning, tagged with whether the walk read the condition
star      go round until a loop head repeats on the current path; cut off and widen at a cap
```

Scoring an `Outcome` (`eval_outcome`) lifts single-value `Eval` by 3-valued minimax:
- `Must`: **Fail** if any arm fails; **Pass** only if all arms pass; else **Undecidable**.
- `May`: **Pass** if all arms pass; **Fail** if all arms fail (broken whichever way the unread branch goes); else **Undecidable** — never a false `Fail` on a guarded or dead branch.
- `Empty`: dropped from its parent fork.

`Outcome::then` is a monad (`tests/step.rs` holds it to the laws: `unit` on either side, associativity, distribution over `must` and `may`, and minimax monotonicity).

**`Core` (Definitional Interpreter, `core.rs`).** Programs lower into seven non-redundant primitives (KAT + structured jumps + calls): `Write`, `Assume`, `Seq`, `Branch(Must | May)`, `Loop`, `Jump(Return | Break | Continue)`, and `Call`. One tiny interpreter `interp<S: Sem>` runs `Core` against any semantics (`OutcomeSem` for `Outcome<ValueCtx>`, or a future MIR/SMT/JS backend) without duplicating control-flow logic. A host-supplied step is still one more step in Observe; none of this is an Invariant or a second Eval.

**Walk ⊂ Observe.** A walk is one way to emit `M`s. Layout JSON and live values are Observe with **no** AST walk.

| Backend | Source | Emits |
|---|---|---|
| Fingers | tests | `.lit` / `.absent` / `.with_wire` |
| Live | JSON / struct after a transition | values |
| Layout | layout JSON | `.with_wire`, or sequential `WireFragment` lowered to `.with_wire` — **not** a rewrite of spec YAML |
| Unfold | `self` / `m` rewrite + literal `if`s; follow callees with Known writes | values on **that arm** |
| Phone book | computed-field helpers | per-field literals (optional) |

Unfold is **one** backend. It is **not** the camera. Layout is **not** Unfold.

**Driver (not a new camera):** `#[derive(Schema)]` Unfolds `{crate}/src` at expand time. Fail is `compile_error!` (`cargo build`). Every rewrite of that type is a site. `#[except("why")]` mutes **that fn as a site** (reason required). Follow from other sites still enters it. `#[transition]` is an extra, per-fn stapler.

**A live value is seen whole.** The derive also writes the Observe for a value
in hand: `conformance_photo(&self)` writes every field — a scalar for each
atom, `Absent` for a `None`, a nested Schema struct with `Others::Absent` — and marks
the photo whole (`Others::Absent`). A field it cannot read is `Present(Unseen)`: there, not known, never
skipped, because a skip in a whole photo would say Absent, which is more than
is known. `conformance_check(&self)` is Eval on that photo: the runtime half
in one line.

**A consumer's build is a driver too.** The derive runs where the struct is
defined, so a downstream crate building an illegal value is invisible to it.
The consumer closes that itself, with one line in its `build.rs`:
`conformance_lang::build::check(&plib::Pay::conformance_schema())` (feature
`build`). There the schema is a **value**, so closure refines run — the
downstream check scores what expand time can only skip. Its findings fail the
build or become native `cargo:warning`s, every file read and `CONFORMANCE` are
declared inputs, and the same settings law governs both drivers, from the
consumer's own `Cargo.toml`.

What the build does with a finding is the crate's setting, not the law: `[package.metadata.conformance]` in its `Cargo.toml` — `check` (error · warn · off), `cannot-tell` (ignore · warn), `paths`, `exclude` — and `CONFORMANCE`, which overrides `check` for one run. Both are build inputs, tracked like the source files. A setting that cannot be read fails the build; it is wiring, not a fact about a value. A warning is a deprecated item, used with a span from the user's source: rustc hides lints in code only a macro wrote.

**Where a value is built.** A site is a fn that takes a value of the Schema's type and changes it — and every place one is **made**, in any fn. A struct literal (`Msg { … }`, or `Self { … }` in its own `impl`) is photographed from what is written in it. `let m = …` of one, or of `Msg::default()`, is followed with `m` as the subject to the end of its block. A constructor — a fn that returns one and takes none — is followed into, with its parameters bound to the arguments, so `Msg::new("hi", None)` is the photo `kind = hi, name = absent`. A literal a site already scores (what a fn that takes a `Msg` returns, or what is assigned to a value being followed) is not scored twice. `#[except]` mutes what a fn builds too.

A struct literal is a new value: what was known before is kept only for a struct update from the subject itself (`..m`). `Msg::default()` is not read, so what it gives is not known.

**A value that leaves is scored as it leaves.** Moved into a call the walk does not follow (`send(m)`, `drop(m)`, `v.push(m)`), the subject leaves the fn there and cannot be used after, so the photo just before is an ending. Handed away and taken back (`m = strip(m)`) is a new value, and forgotten.

**Path split:** don’t union ctxs across `if` arms. Eval each return. `else` of `kind=="hi"` **excludes** hi — `do_m` there is not the hi tuple.

**A test that names several values splits the path: one path per value.** `if kind == "hi" || kind == "bye"` on a field nobody wrote is two `then` paths — one where kind is hi, one where it is bye — and one `else`. So is a `match` arm `"hi" | "bye"`. A photo holds one value per field, or a hole; it never holds "one of these". Packing the paths into one photo is the union this law forbids: it loses which value of one field went with which value of another, and every reader would have to unpack it again.

A test **narrows** the photo; it does not overwrite it. Each branch sees what was already known *and* what the test adds. `if kind == "hi"` on a photo that says bye has no `then` path; on a field nobody wrote, `then` is hi and `else` excludes it. A branch whose test cannot hold is not a path — and a test that is a **literal** runs as the literal says: `if true` has no else path, `while true` is a `loop`, `while false` has no body, a `for` over a literal range that is never empty enters at least once, and over an empty one not at all. Only a literal says; a test or range the walk cannot read keeps both paths.

A **loop** is the same law, repeated. A trip round the body is one more branch, with the standing of an `if` (`Must` when the condition reads a Schema field; `May` when the condition or iterator is unread) — nothing is unioned. The photos at the top of the loop are tracked along the current path until a trip brings back one already seen; that back-edge yields `Empty`, since every finite way out is already explored from that loop head. A path leaves by the test failing, by `break` (to the loop it names), or by `return`. `while` and `for` have a path that skips the body; `loop` does not. A loop that keeps making new photos is cut off at 32, and only the fields the loop body can write are forgotten — fields untouched by the loop stay known.

Only the fn's last line is its return. The same line at the end of an `if` block or a loop body in the middle of the fn is just the last thing that block does, with or without its semicolon.

A `match` in statement position is an `if` with more arms. Each arm is a path; a string pattern on a field narrows as a test does, and what it takes is gone for the arms below — unless a guard lets the arm decline.

**What the walk cannot read, it forgets.** Skipping an unread line keeps a photo of a value that may be gone. So a line the walk does not follow is read for what it *could* write, and those fields lose their label: a place that is assigned (`m.a.b = …`, `m.a += …`), borrowed `&mut`, or has a method called on it that is not known to only read (`m.name.take()`). `&mut m` handed to code outside the file forgets every field. A macro is read as a list of expressions when it is one, and forgets every field when it is not and names the subject. This holds in a `let`, in a test, inside a closure, and on the right of a write. A fn in the same file is followed instead, also behind `?`.

**A call the walk does not follow**, in this order:

1. **Follow it.** The crate is one table of fns: a call is followed into whichever file holds its body. Two bodies under one name are not followed — which runs is not a fact about the name.
2. **Else its author's word.** `#[reads("why")]` says it does not change the message; `#[writes(name, …, "why")]` says it may change those fields and no others. The reason is required, and the macro refuses a claim without one. A claim never overrules a body the walk can read.
3. **Else its signature.** `&self` / `&Msg` cannot write it. `&mut self` / `&mut Msg` may write any of it. `self` / `Msg` takes it, and what comes back is a new value. This assumes no interior mutability (`Cell`, `RefCell`) behind `&self` — a message struct with that should say so with `#[writes]`.
4. **Else it may have done anything**, and every field is forgotten. That is a method on the subject the crate does not define, and a call outside the crate that takes the subject or `&mut` of it.

A shared borrow (`log(&m)`) cannot write, whoever is called. Wrapping is not changing: a call to a constructor (`Ok(m)`, `Some(m)`, a capitalised name, by Rust's own convention) or `T::new(m)` / `T::from(m)` keeps the photo.

**Field follow (law of `=`):** a write is Observe of the RHS at that field. Tuple follow stays `helper(self)` (callee is the Schema). Slot follow walks `take().map(|m| m.foo())`, binds params to Schema fields (`message_version` is `self.message_version`), and reuses match-split on those names (`"12" => "09"`). Same file, depth 8. Unknown if we cannot name the result.

---

## Two shapes, one algebra

**JSON messages:** Schema `when` (version, cancel, channel). Observe live and/or Unfold a transition. Proptest: generate → run → eval.

**Fixed-width records:** spec → Schema (`at`/`width` / domain). Layout JSON → Observe `.with_wire` → eval (+ tiling). Values = a **second** Observe.

A consumer's checker is this algebra with its own Observe backends and drivers — never a second checker. Green must mean red is reachable: a check that cannot fail is not a check, and silence on the wire is not permission when the document enumerated the domain.

---

## Now

1. **Observe API** — `Fact` + `observe` fold; locators seat the read.
2. **Unfold** — AST Observe: `self`/`m` rewrite, path split, field-follow, Unobserved ≠ Fail.
3. **Law in sugar** — `when(P, I)` photo; `when(P, rewrite I)` edit; tiling; `refine`; `unique`; list `one_of` each.
4. **Nested** — `Partial::Object`; lift walks a Schema struct (`report.code`). `#[leaf]` opts out. Sums / leaves / structs without Schema are not walked.
5. **YAML** — all legality is under generated `schemas`: locators plus `one_of` / `matches` / `defined` / `unique` / `when`, transitions as `rewrites`, and consumer predicate names as `refine`. The consumer resolves those names to `Refine a`; they are not kernel arms. Layout, runtime config and Rust sources are Observe backends for the same Eval.
6. **Frontend** — `SchemaData` / `InvData` / `Refines`: data lowers to `Schema`; a domain
   name resolves at build; unknown name or bad pattern is a build error, not a dropped
   invariant. `Refine` is the only arm that does not cross.
7. **Host** — `refine_score` is `a → Score`; a foreign host resolves a name to an id and its
   callables live for one Eval. Value-dependent non-answers are Undecidable; wiring errors
   throw. Unknown crosses outside the value tree.
   `serde` is an optional feature: the data form crosses, the kernel gains no dependency.
8. **Value** — a scalar has a kind (string · number · boolean · null); a record can be seen
   **whole**, and then a missing name is Absent. `Refine Value` reads a whole Known value, and
   is Undecidable on a photo with a hole. The host hands over `values` (an observation) or
   `value` (the value itself).
9. **Zod** — any Zod schema lowers. Scalars and their kinds, bounds, lengths, patterns and formats,
   "or null", objects (open, strict, catchall), records, lists, tuples, unions (plain, tagged,
   exactly-one) and schemas that contain themselves are data; the rest is asked of Zod as
   a `Refine Value`; `report` says which. An oracle test holds every verdict to Zod's.
10. **Transition** — a transition is one photo: `joined` seats pre / post / data;
    all readers resolve alike (predicates and the scored slot included,
    γ-tested through records); a computed relation is a ghost under a
    writer-derived `#` namespace; name clashes are seat-time errors; `defs`
    clash loudly; a schema has a content id.

**Next (honest):** A
ghost's computation is the camera's word — the guard is the rule generated
beside it and a planted-bug test, not Eval. A schema that states one rule
from two seats (a flat leaf and a nested walk) reports one violation from
each seat. `#[when(P, shape(scalar\|array))]` (one string on one version / a list on another); a language-owned layout-file reader. `unique` compares scalar items only: an item it cannot compare (a record, a list, an absent) leaves the list Undecidable, never Pass — whether two equal records are a duplicate is not decided yet. Unfold still writes strings only, and never a whole record — so a `Refine Value` is Undecidable at expand time. A `#[derive(Default)]` is not read, though its values are known. A value only reaches the build through literals: a field set from a variable, an argument or a file is not known, and gives no verdict. A method or helper outside the crate that takes the message is forgotten on (rule 4): it has no signature or body here, and an author cannot annotate what is not theirs. How often that happens on real code is not yet measured. `#[reads]` / `#[writes]` are trusted, like `#[except]`: a wrong one is a wrong answer. Zod, asked and not read: a record whose names have a rule of their own, `multipleOf`, a pattern with a piece that has no Rust rewrite, the formats that run code (url, ipv6, base64, jwt, duration), a transform's function and what a catch puts in place, and code (`refine`, `custom`). The photo still cannot hold a `Date`, a bigint, a `Map` or a `Set`: those are holes, so a rule about them is Undecidable even when Zod is asked. Not kernel: `shape` as `#`, rustc `typeof` as *P*, a left-over code read as a one-member `one_of` (that is not the version's set).

Not in scope unless we reopen: Lean / ∀ `for_protocol`, rewriting a consumer's `map()` so the walk can see it.

**One line:** Schema = region; Refine = `a → Score`; lift writes the starting refine from `τ`; `when` picks a slice; Rewrite = one write; a transition = one photo; Observe = fold (and computes, as ghosts); Eval = filter.
