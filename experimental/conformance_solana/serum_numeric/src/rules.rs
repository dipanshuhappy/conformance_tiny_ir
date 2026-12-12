//! The laws. Every one is an existing arm — `eq_field`, `ge_field`,
//! `le_field`, `one_of_atoms`, `each`, `when` — on an ordinary photo path
//! or an ordinary `#` ghost place. No arithmetic here: the ghosts did it.
//!
//! Some schemas state a **candidate** law — a rule someone might write
//! that the program does not keep. Tests run those too, to show Tiny Fails
//! them on real bytes for the named reason; they are marked "candidate".

use solana_observe::path_field;
use tiny_ir::{
    each, eq_field, ge_field, le_field, one_of_atoms, pred_eq, when, Atom, Invariant, Schema,
};

use crate::ghosts::{avg_fee_ns, books_ns, deposit_ns, fee_ns, ledger_ns, snapshot_ns};

fn schema(name: &str, fields: Vec<tiny_ir::Field>) -> Schema {
    Schema {
        name: name.into(),
        width: None,
        fields,
        rewrites: vec![],
        rest: None,
    }
}

fn zero() -> Invariant {
    one_of_atoms(vec![Atom::Num(0.0)])
}

/// Per operation (one `MatchOrders`): the booked fee counter is what the
/// v1 rule books for the fills this step pushed — as a number and as
/// digits — and a step that filled a taker order charged a fee.
pub fn fee_step_rules() -> Schema {
    let ns = fee_ns();
    schema(
        "serum_v1::MatchOrders fee (per op)",
        vec![
            path_field(
                "market.pc_fees_accrued",
                vec![
                    eq_field(&ns.key("expected_pc_fees")),
                    ge_field(&ns.key("step_fee_floor")),
                ],
            ),
            path_field(
                "market.pc_fees_accrued_dec",
                vec![eq_field(&ns.key("expected_pc_fees_dec"))],
            ),
        ],
    )
}

/// Candidate (per op): the textbook `floor(notional · fee_rate_bps /
/// 10 000)` with the market's own `fee_rate_bps` word.
pub fn floor_model_rules() -> Schema {
    schema(
        "candidate: fee = floor(notional * market.fee_rate_bps / 10000)",
        vec![path_field(
            "market.pc_fees_accrued",
            vec![eq_field(&fee_ns().key("floor_model_pc_fees"))],
        )],
    )
}

/// Region 1, per op: every booked coin size is a whole number of coin
/// lots; a `NewOrder`'s coin deposit is too; so is the coin vault.
pub fn coin_lot_rules() -> Schema {
    let d = deposit_ns();
    schema(
        "serum_v1 coin lot alignment",
        vec![
            path_field(&fee_ns().key("fill_coin_rem"), vec![each(zero())]),
            path_field(&d.key("coin_deposit_rem"), vec![zero()]),
            path_field(&d.key("coin_vault_rem"), vec![zero()]),
        ],
    )
}

/// Candidate: a `NewOrder`'s pc deposit is a whole number of pc lots.
pub fn pc_lot_rules() -> Schema {
    schema(
        "candidate: pc deposit is pc-lot aligned",
        vec![path_field(
            &deposit_ns().key("pc_deposit_rem"),
            vec![zero()],
        )],
    )
}

/// Region 2: the vault holds exactly what the books owe — every
/// open-orders total plus fees — whenever no event is in flight (a
/// pending event is a credit not yet posted to any open-orders account).
/// Stated on numbers and on digits.
pub fn books_rules() -> Schema {
    let b = books_ns();
    let quiet = || pred_eq("event_q.count", "0");
    schema(
        "serum_v1 books == vault (whole ledger)",
        vec![
            path_field(
                "coin_vault.amount",
                vec![when(quiet(), eq_field(&b.key("coin_owed")))],
            ),
            path_field(
                "pc_vault.amount",
                vec![when(quiet(), eq_field(&b.key("pc_owed")))],
            ),
            path_field(
                "coin_vault.amount_dec",
                vec![when(quiet(), eq_field(&b.key("coin_owed_dec")))],
            ),
            path_field(
                "pc_vault.amount_dec",
                vec![when(quiet(), eq_field(&b.key("pc_owed_dec")))],
            ),
        ],
    )
}

/// Candidate: the same books law with no scope — also while events are in
/// flight.
pub fn books_rules_unscoped() -> Schema {
    let b = books_ns();
    schema(
        "candidate: books == vault, events in flight too",
        vec![path_field(
            "pc_vault.amount_dec",
            vec![eq_field(&b.key("pc_owed_dec"))],
        )],
    )
}

/// Region 2: Σ deposits (the market's `deposits_total + fees_accrued`)
/// == the vault now + Σ withdrawals — on digits, exact at any size.
pub fn lifetime_rules() -> Schema {
    let l = ledger_ns();
    schema(
        "serum_v1 lifetime conservation (trace fold)",
        vec![
            path_field(
                &l.key("gross_coin_dec"),
                vec![eq_field(&l.key("vault_plus_withdrawn_coin_dec"))],
            ),
            path_field(
                &l.key("gross_pc_dec"),
                vec![eq_field(&l.key("vault_plus_withdrawn_pc_dec"))],
            ),
        ],
    )
}

/// The same lifetime law on numbers: decided below 2^53, open above.
pub fn lifetime_rules_num() -> Schema {
    let l = ledger_ns();
    schema(
        "serum_v1 lifetime conservation (numbers)",
        vec![
            path_field(
                &l.key("gross_coin"),
                vec![eq_field(&l.key("vault_plus_withdrawn_coin"))],
            ),
            path_field(
                &l.key("gross_pc"),
                vec![eq_field(&l.key("vault_plus_withdrawn_pc"))],
            ),
        ],
    )
}

/// Candidate (region 2): the booked fee total is the exact nominal total
/// rounded once — rounding residue does not accumulate.
pub fn tight_rounding_rules() -> Schema {
    let l = ledger_ns();
    schema(
        "candidate: booked fees == round(exact cumulative fee)",
        vec![path_field(
            "market.pc_fees_accrued",
            vec![
                ge_field(&l.key("exact_net_floor")),
                le_field(&l.key("exact_net_ceil")),
            ],
        )],
    )
}

/// Region 2: the booked fee total is at least the exact total, and over
/// it by less than one unit per rounding the program does.
pub fn bounded_rounding_rules() -> Schema {
    let l = ledger_ns();
    schema(
        "serum_v1 rounding residue bounded per rounding",
        vec![path_field(
            "market.pc_fees_accrued",
            vec![
                ge_field(&l.key("exact_net_floor")),
                le_field(&l.key("residue_bound")),
            ],
        )],
    )
}

/// Region 2: the lifetime average net fee per filled taker order is at
/// least `threshold`.
pub fn avg_fee_rules(threshold: u64) -> Schema {
    schema(
        "serum_v1 lifetime average fee >= threshold",
        vec![path_field(
            "market.pc_fees_accrued",
            vec![ge_field(&avg_fee_ns(threshold).key("min_fees"))],
        )],
    )
}

/// One mainnet snapshot (no trace): coin deposits are coin-lot aligned
/// (region 1); the vault never holds more than was credited.
pub fn snapshot_rules() -> Schema {
    let s = snapshot_ns();
    schema(
        "serum_v1 market snapshot",
        vec![path_field(&s.key("coin_deposits_rem"), vec![zero()])],
    )
}

/// Candidate on a snapshot: pc deposits are pc-lot aligned.
pub fn snapshot_pc_lot_rules() -> Schema {
    schema(
        "candidate: pc_deposits_total is pc-lot aligned",
        vec![path_field(
            &snapshot_ns().key("pc_deposits_rem"),
            vec![zero()],
        )],
    )
}

/// Candidate on a snapshot: under the floor model a market whose
/// `fee_rate_bps` is 0 has accrued no fee.
pub fn snapshot_floor_model_rules() -> Schema {
    schema(
        "candidate: fee_rate_bps == 0 => pc_fees_accrued == 0",
        vec![path_field(
            "market.pc_fees_accrued_dec",
            vec![when(
                pred_eq("market.fee_rate_bps_dec", "0"),
                tiny_ir::one_of(&["0"]),
            )],
        )],
    )
}

/// A snapshot with its vaults: a vault holds no more than its side was
/// ever credited (`deposits_total + fees_accrued`). Equality needs the
/// withdrawals, which no snapshot holds.
pub fn snapshot_vault_rules() -> Schema {
    let s = snapshot_ns();
    schema(
        "serum_v1 vault <= credited (snapshot)",
        vec![
            path_field("coin_vault.amount", vec![le_field(&s.key("coin_credited"))]),
            path_field("pc_vault.amount", vec![le_field(&s.key("pc_credited"))]),
        ],
    )
}
