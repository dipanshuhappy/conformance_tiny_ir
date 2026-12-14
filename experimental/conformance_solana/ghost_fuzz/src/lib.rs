//! A fuzzer + ghost oracle, on mock programs with *known* planted bugs.
//!
//! This demonstrates one half of overflow/drain hunting: Tiny as the **oracle**.
//! The "programs" here are our own small functions — one correct, one with a
//! planted bug — so this is checker-correctness testing, not a search against
//! any real system. The fuzzer (in the tests) throws inputs; Tiny's ghost
//! computes the expected result in **exact wide arithmetic** and compares. A
//! drain (a forgotten subtraction) and an overflow (a u64 wraparound) are the
//! same symptom: the program's persisted result disagrees with exact math.
//!
//! The key property the tests prove: Tiny flags an input **iff** the program
//! truly diverged from exact arithmetic — no false alarm, no miss. The ghost
//! works in `u128` and seats values as **decimal strings**, so `eq_field`
//! compares them exactly — no f64, no 2^53 rounding to hide a wrap behind.
//!
//! The law is the drain/conservation law already in the kernel; this crate
//! adds no arm. Observe computes (the ghost, in u128); Eval only compares.

use conformance_lang::{
    eq_field, joined, Field, GhostNs, Invariant, Locator, Schema, ValueCtx,
};

/// The namespace of the withdraw oracle's expectation.
pub fn withdraw_ns() -> GhostNs {
    GhostNs::derive("ghost-fuzz:withdraw expected v1")
}

/// The namespace of the notional (size*price) oracle's expectation.
pub fn notional_ns() -> GhostNs {
    GhostNs::derive("ghost-fuzz:notional expected v1")
}

fn field(name: &str, inv: Vec<Invariant>) -> Field {
    Field {
        name: name.into(),
        locator: Locator::Path(name.into()),
        invariants: inv,
        wire: None,
    }
}

fn schema(name: &str, fields: Vec<Field>) -> Schema {
    Schema {
        name: name.into(),
        width: None,
        fields,
        rewrites: vec![],
        rest: None,
    }
}

/// Read one decimal-string field out of a joined part.
fn read_u64(ctx: &ValueCtx, part: &str, member: &str) -> Option<u64> {
    use conformance_lang::{Atom, Partial, Slot};
    match ctx.read(part) {
        Slot::Present(Partial::Object(m)) => match m.read(member) {
            Slot::Present(Partial::Scalar(Atom::Str(s))) => s.parse().ok(),
            _ => None,
        },
        _ => None,
    }
}

// --- the programs under test (ours; one correct, one planted) ---

/// A correct withdraw: the balance drops by exactly the amount taken.
pub fn withdraw_correct(pre: u64, amount: u64) -> u64 {
    pre - amount
}

/// The drain bug: the program pays out but forgets to subtract.
pub fn withdraw_drain(pre: u64, _amount: u64) -> u64 {
    pre
}

/// A correct notional: size*price, which cannot overflow because it is done
/// in wide arithmetic — but the *result type* here is u64, so a caller that
/// truly needs u128 must carry it; this models a program that saturates
/// safely by refusing (returns the low word only when it fits).
pub fn notional_u64_wrap(size: u64, price: u64) -> u64 {
    // the planted bug: multiply in u64, silently wrapping on overflow
    size.wrapping_mul(price)
}

// --- the cameras: build one transition photo, then the ghost ---

/// Photograph a withdraw and write the exact expected post as a ghost.
pub fn withdraw_txn(pre: u64, amount: u64, program: fn(u64, u64) -> u64) -> ValueCtx {
    let data = ValueCtx::default().lit("amount", amount.to_string());
    let pre_ctx = ValueCtx::default().lit("balance", pre.to_string());
    let post = ValueCtx::default().lit("balance", program(pre, amount).to_string());
    let txn = joined([("pre", pre_ctx), ("data", data), ("post", post)])
        .expect("three parts, three names");
    match (read_u64(&txn, "pre", "balance"), read_u64(&txn, "data", "amount")) {
        (Some(p), Some(a)) if p >= a => txn.ghost(
            &withdraw_ns(),
            "balance",
            conformance_lang::Fact::Lit((p - a).to_string()),
        ),
        _ => txn, // cannot read, or would underflow: no ghost, rule open
    }
}

/// The withdraw law: `post.balance == #…/balance` (exact).
pub fn withdraw_schema() -> Schema {
    schema(
        "withdraw",
        vec![field("post.balance", vec![eq_field(&withdraw_ns().key("balance"))])],
    )
}

/// Photograph a notional computation and write the exact (u128) expected
/// product as a decimal-string ghost.
pub fn notional_txn(size: u64, price: u64, program: fn(u64, u64) -> u64) -> ValueCtx {
    let data = ValueCtx::default()
        .lit("size", size.to_string())
        .lit("price", price.to_string());
    let post = ValueCtx::default().lit("notional", program(size, price).to_string());
    let txn = joined([("data", data), ("post", post)]).expect("two parts");
    match (read_u64(&txn, "data", "size"), read_u64(&txn, "data", "price")) {
        (Some(s), Some(p)) => {
            let exact = (s as u128) * (p as u128); // wider than the program
            txn.ghost(
                &notional_ns(),
                "notional",
                conformance_lang::Fact::Lit(exact.to_string()),
            )
        }
        _ => txn,
    }
}

/// The notional law: `post.notional == #…/notional` (exact, u128 vs the
/// program's u64 — a wrap shows up here as a mismatch).
pub fn notional_schema() -> Schema {
    schema(
        "notional",
        vec![field("post.notional", vec![eq_field(&notional_ns().key("notional"))])],
    )
}

/// True when Tiny reports the transition illegal (a drain / wrap caught).
pub fn flags(schema: &Schema, txn: &ValueCtx) -> bool {
    conformance_lang::eval_schema(schema, txn, None).fails().next().is_some()
}
