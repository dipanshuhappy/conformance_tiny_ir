# conformance_tiny_ir

Annotate a Rust struct. **`cargo build` fails if your code constructs an illegal value.** The same rules run at **runtime** on a filled-in instance.

## Add it

```toml
conformance_lang = { git = "https://github.com/dipanshuhappy/conformance_tiny_ir", package = "conformance_lang" }
conformance_macros = { git = "https://github.com/dipanshuhappy/conformance_tiny_ir", package = "conformance_macros" }
```

Pin `rev` if you want a freeze.

## Example

`kind` is `"hi"` or `"bye"`. If `kind` is `"hi"`, `name` must be set.

```rust
use conformance_macros::Schema;

#[derive(Schema)]
struct Msg {
    #[enum_("hi", "bye")]
    kind: String,
    #[required_if(kind = "hi")]
    name: Option<String>,
}
```

| Value | Result |
|---|---|
| `kind = "hi"`, `name = Some("Ada")` | ok |
| `kind = "bye"`, `name = None` | ok |
| `kind = "hi"`, `name = None` | **error** |
| `kind = "hi"` and `name` never written | not an error — only known fields are checked |

### Compile time

`#[derive(Schema)]` walks `src/` when the crate compiles. It looks at every place a `Msg` is **made** — a struct literal, `let m = Msg { … }`, `Msg::default()`, a constructor like `Msg::new("hi", None)` — and every fn that takes one and changes it. It follows field writes, `if` / `match` arms, loops, and helpers in any file of the crate. Any path that **definitely** ends with `kind = "hi"` and `name = None` is a `compile_error!`. A value it cannot see — a field set from a variable, an argument or a file — is not an error.

```rust
fn greet(mut m: Msg) -> Msg {
    m.kind = "hi".into();
    m.name = None;          // cargo build fails: name is required when kind is hi
    m
}

fn for_kind(mut m: Msg) -> Msg {
    if m.kind == "hi" {
        m.name = Some("Ada".into());
        return m;           // this arm is ok
    }
    m.name = None;          // else: kind is not hi — ok
    m
}

fn make() -> Msg {
    Msg { kind: "hi".into(), name: None }   // fails too: a value is checked where it is made
}

fn via_helper(m: Msg) -> Msg {
    bad(m)                  // still fails: bad() writes hi + None
}

fn bad(mut m: Msg) -> Msg {
    m.kind = "hi".into();
    m.name = None;
    m
}
```

### Configure it

It is on by default: any crate that uses `#[derive(Schema)]` is checked by `cargo build`, `cargo check` and `cargo test`. To change that, add this to the crate's own `Cargo.toml` (every setting is optional):

```toml
[package.metadata.conformance]
check = "error"            # "error" (default): an illegal value fails the build
                           # "warn": report it, and build anyway
                           # "off": do not walk the code at all
cannot-tell = "ignore"     # "warn": also list where the build could not decide
paths = ["src"]            # where to walk: folders or files, from the crate root
exclude = ["src/fixtures"] # never walk these — e.g. code that builds illegal values on purpose
```

For one run, `CONFORMANCE` overrides `check`:

```bash
CONFORMANCE=off  cargo build    # skip it
CONFORMANCE=warn cargo build    # see everything, fail nothing
```

A change to either is picked up on the next build. A setting that cannot be read — an unknown key, a misspelled value, a folder in `paths` that does not exist — fails the build and names it; it is never quietly the default. A folder in `exclude` that does not exist is fine: it leaves out nothing. A warning reads `warning: use of deprecated constant …: conformance …`: on stable Rust that is the only way a macro can warn. `#![allow(deprecated)]` would hide it.

Mute one function (tests / fixtures) with a reason. Other functions that call it are still checked.

```rust
#[conformance_macros::except("fixture for the illegal case")]
fn compute_hi(mut m: Msg) -> Msg {
    m.kind = "hi".into();
    m.name = None;
    m
}
```

### Runtime

Same rules, on values you already have (JSON, a test, a live struct you copied into a context):

```rust
use conformance_lang::{eval_schema, ValueCtx};

let schema = Msg::conformance_schema();

let bad = ValueCtx::default().lit("kind", "hi").absent("name");
assert!(!eval_schema(&schema, &bad, None).ok());

let good = ValueCtx::default().lit("kind", "hi").lit("name", "Ada");
assert!(eval_schema(&schema, &good, None).ok());
```

`.lit` is a known string. `.absent` is an explicit `None`. A field you omit is skipped, not treated as `None`.

## More on the same struct

Allowed strings: `#[enum_("hi", "bye")]`.  
`Option<T>` may be missing unless `#[required_if(...)]` says otherwise.  
A whole-string pattern is checked at **build time too**, because a pattern is data:

```rust
#[matches("[0-9]{16}")]
card_number: Option<String>,   // Payment::card("4111") is a compile error
```

A custom check that needs code is a closure you own — runtime only, since the macro can read a closure but not run it:

```rust
#[refine(|s| s.chars().count() == 2 && s.chars().all(|c| c.is_ascii_digit()))]
eci: Option<String>,
```

Or a named function: `fn eci() -> Refine<str> { refine(|s| …) }` then `#[refine(eci)]`. Nested structs that also `#[derive(Schema)]` are checked field-by-field (`report.code`). Put `#[leaf]` on a field to skip that.

```bash
cargo build                 # illegal construction → compile_error
cargo test -p conformance_lang
```

## Replacing a test suite

[`examples/payment`](examples/payment) is a crate whose validity tests are deleted: the rules live on the struct, the build is the test, and `tests/replaced.rs` proves each former test is now a compile error. What remains is behavior and the runtime boundary.
