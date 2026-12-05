# payment_demo — a test suite, replaced

A `Payment` is paid by `card`, `upi` or `cash`; a card payment names a
16-digit card; a UPI payment names an address with an `@`.

The classic suite for that is six tests:

```rust
#[test] fn unknown_method_is_rejected()      { /* build it, assert error */ }
#[test] fn card_without_number_is_rejected() { /* build it, assert error */ }
#[test] fn upi_without_address_is_rejected() { /* build it, assert error */ }
#[test] fn short_card_number_is_rejected()   { /* build it, assert error */ }
#[test] fn address_without_at_is_rejected()  { /* build it, assert error */ }
#[test] fn legal_payments_are_accepted()     { /* build them, assert ok  */ }
```

This crate has none of them. The rules are on the struct
([`src/lib.rs`](src/lib.rs)), and `cargo build` checks every place a
`Payment` is made or changed — the constructors *are* the old acceptance
test, and each old rejection test is now a value that cannot be written in
this crate at all. [`tests/replaced.rs`](tests/replaced.rs) proves it: it
appends each former test's illegal value to a copy of this crate and
requires the build to fail for the old assertion's reason.

What a schema cannot absorb stays, in [`tests/behavior.rs`](tests/behavior.rs):

- **behavior** — a card's fee is 150 bps: legal is not the same as right;
- **the runtime boundary** — a value that arrives while the program runs did
  not exist at build time, so one `eval_schema` line checks it with the same
  rules, and one smoke test covers that wiring.

One honest limit stays: the build reads values, not code. A card number from
a variable is "can't tell", not an error — set `cannot-tell = "warn"` in
`Cargo.toml` to print that list, which is exactly the tests still worth
writing. The other limit closed: a *downstream* crate checks itself with one
line in its own `build.rs` —
`conformance_lang::build::check(&payment_demo::Payment::conformance_schema())`
— where the schema is a value, so even closure refines run.
