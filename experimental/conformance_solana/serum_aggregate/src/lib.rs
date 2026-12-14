//! Whole-ledger solvency for the Serum DEX — an **aggregate** conformance law.
//!
//! A market is solvent when its vault covers everything it owes:
//!
//! ```text
//! Σ over all open-orders of native_pc_free  +  market.pc_fees_accrued  ≤  pc_vault.amount
//! ```
//!
//! This is a law **no single instruction can evaluate**. A `SettleFunds` sees
//! exactly one open-orders account; it can never sum them. So the protocol's
//! per-instruction checks are blind to it by construction. Tiny is not: the
//! law is an Observe **fold** writing a computed-fact ghost, and one ordinary
//! `ge_field` rule.
//!
//! This crate is a conformance-coverage exercise — the subject under test is
//! the Tiny checker. It judges seated photos (balanced and deliberately
//! unbalanced local fixtures); it never drives a live program. The decoded
//! numbers come from real bytes, so each test can genuinely go red.
//!
//! Division of labor, unchanged: the fold **computes** the sum (consumer
//! code, the trusted side); Eval only **compares**. A fold that cannot read
//! one of the accounts it was handed writes no ghost, and the rule stays open
//! — never a guess.
//!
//! **Completeness is an Observe duty, not an Eval one.** The fold sums the
//! open-orders photos it is *given*. Whether that set is *every* open-orders
//! account of the market is the camera's job (a `getProgramAccounts`
//! enumeration). An omitted account undercounts the sum, so "Pass" here means
//! "solvent over the accounts provided" — Unobserved is not completeness.

use conformance_lang::{ge_field, Atom, Fact, GhostNs, Partial, Schema, Slot, ValueCtx};
use solana_observe::{account_field, observe_account, path_field, Codec, Codecs};

/// The namespace of the solvency fold: writer-derived, so no message field
/// can collide with its ghost and no other step can claim it.
pub fn solvency_ns() -> GhostNs {
    GhostNs::derive("serum:ledger-solvency v1")
}

/// The ghost member that carries Σ(owed) for the price-currency side.
pub const PC_OWED: &str = "pc_owed";

/// A minimal `OpenOrders` layout — only the fields the solvency fold reads.
///
/// The free balances decode as **numbers** (`U64LeNum`): a sum enters an
/// order (`ge_field`), and order is about numbers, not digit strings. A free
/// balance over 2^53 decodes to `Unknown` (U64LeNum's honesty bound), and
/// then the fold writes no ghost — Tiny will not sum a number it cannot hold.
pub fn open_orders_schema() -> (Schema, Codecs) {
    let schema = Schema {
        name: "serum::OpenOrders".into(),
        width: None,
        fields: vec![
            account_field("native_coin_free", 77, 8, vec![]),
            account_field("native_pc_free", 93, 8, vec![]),
        ],
        rewrites: vec![],
        rest: None,
    };
    let codecs = [
        ("native_coin_free", Codec::U64LeNum),
        ("native_pc_free", Codec::U64LeNum),
    ]
    .into_iter()
    .collect();
    (schema, codecs)
}

/// Build one open-orders account's bytes with a chosen free balance. A
/// `None` for `pc_free` leaves that slot past the end of the buffer, so the
/// camera reads it Absent (the account the fold cannot sum).
pub fn open_orders_bytes(pc_free: Option<u64>, coin_free: u64) -> Vec<u8> {
    let end = if pc_free.is_some() { 101 } else { 93 };
    let mut b = vec![0u8; end];
    b[0..5].copy_from_slice(b"serum");
    b[5] = 5; // Initialized | OpenOrders
    b[77..85].copy_from_slice(&coin_free.to_le_bytes());
    if let Some(pc) = pc_free {
        b[93..101].copy_from_slice(&pc.to_le_bytes());
    }
    b
}

/// Photograph one open-orders account for the fold.
pub fn observe_open_orders(bytes: &[u8]) -> ValueCtx {
    let (schema, codecs) = open_orders_schema();
    observe_account(&schema, &codecs, bytes)
}

/// Read one decoded number from a photo, or `None` if it was not seated as a
/// known number (Unknown / Absent / unobserved).
fn num(ctx: &ValueCtx, field: &str) -> Option<f64> {
    match ctx.read(field) {
        Slot::Present(Partial::Scalar(Atom::Num(n))) => Some(*n),
        _ => None,
    }
}

/// The solvency fold: Σ(native_pc_free) over the given open-orders photos,
/// plus the market's accrued fees, as the ghost `pc_owed`; and the vault
/// balance seated beside it as `pc_vault_amount`.
///
/// If any open-orders photo cannot be read as a number, the fold writes **no
/// ghost**: the aggregate is unknown, and the solvency rule stays open.
pub fn observe_ledger(pc_fees_accrued: u64, pc_vault_amount: u64, open_orders: &[ValueCtx]) -> ValueCtx {
    let ctx = ValueCtx::default().put("pc_vault_amount", Fact::Num(pc_vault_amount as f64));
    let mut owed = pc_fees_accrued as f64;
    for oo in open_orders {
        match num(oo, "native_pc_free") {
            Some(free) => owed += free,
            None => return ctx, // a hole in the sum: no ghost, rule open
        }
    }
    ctx.ghost(&solvency_ns(), PC_OWED, Fact::Num(owed))
}

/// The solvency law, over the ledger summary photo: the vault must be at
/// least what the market owes.
///
/// `pc_vault_amount ≥ #…/pc_owed`. Solvent → Pass; owed over vault → Fail;
/// the ghost not written (a hole in the sum) → the compared path is
/// unobserved → Undecidable, never a guess.
pub fn ledger_schema() -> Schema {
    Schema {
        name: "serum::Ledger".into(),
        width: None,
        fields: vec![path_field(
            "pc_vault_amount",
            vec![ge_field(&solvency_ns().key(PC_OWED))],
        )],
        rewrites: vec![],
        rest: None,
    }
}
