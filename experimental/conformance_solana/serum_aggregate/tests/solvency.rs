//! Does Tiny correctly judge a whole-ledger solvency law — one no single
//! Serum instruction can evaluate? Balanced ledgers Pass; a ledger that owes
//! more than its vault holds Fails, named; a ledger with an unreadable
//! open-orders account is left open, never guessed.

use conformance_lang::{eval_schema, FindingKind, ValueCtx};
use serum_aggregate::{
    ledger_schema, observe_ledger, observe_open_orders, open_orders_bytes, solvency_ns, PC_OWED,
};

fn verdict(summary: &ValueCtx) -> (usize, usize) {
    let report = eval_schema(&ledger_schema(), summary, None);
    (
        report.fails().count(),
        report
            .findings
            .iter()
            .filter(|f| f.kind == FindingKind::Undecidable)
            .count(),
    )
}

/// Three open-orders accounts owe 100 + 200 + 50 = 350; fees 10; vault 500.
/// 360 ≤ 500: the ledger is solvent, and Tiny says so.
#[test]
fn a_solvent_ledger_passes() {
    let oos = [
        observe_open_orders(&open_orders_bytes(Some(100), 0)),
        observe_open_orders(&open_orders_bytes(Some(200), 0)),
        observe_open_orders(&open_orders_bytes(Some(50), 0)),
    ];
    let summary = observe_ledger(10, 500, &oos);
    assert_eq!(verdict(&summary), (0, 0));
}

/// The exact boundary: owed == vault is still solvent (≥, not >).
#[test]
fn owed_equal_to_the_vault_is_solvent() {
    let oos = [observe_open_orders(&open_orders_bytes(Some(490), 0))];
    let summary = observe_ledger(10, 500, &oos); // 490 + 10 == 500
    assert_eq!(verdict(&summary), (0, 0));
}

/// The aggregate break: each account's claim is individually fine, and a
/// `SettleFunds` on any one of them would pass — but together they claim
/// 300 + 300 = 600 plus 50 fees against a 500 vault. No single instruction
/// can see this; the fold does, and Tiny Fails it, naming the ghost.
#[test]
fn a_ledger_that_owes_more_than_the_vault_fails() {
    let oos = [
        observe_open_orders(&open_orders_bytes(Some(300), 0)),
        observe_open_orders(&open_orders_bytes(Some(300), 0)),
    ];
    let summary = observe_ledger(50, 500, &oos); // owed 650 > vault 500
    let report = eval_schema(&ledger_schema(), &summary, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "pc_vault_amount");
    // the message names both numbers: vault 500 is not ≥ owed 650
    assert!(fails[0].message.contains("500"), "{}", fails[0].message);
    assert!(fails[0].message.contains("650"), "{}", fails[0].message);
    // and the compared place is the solvency ghost, under its `#` namespace
    assert!(
        fails[0].message.contains(&solvency_ns().key(PC_OWED)),
        "{}",
        fails[0].message
    );
}

/// An open-orders account the camera could not read (its free slot is past
/// the end of a truncated buffer → Absent): the sum has a hole, the fold
/// writes no ghost, and the rule is left open. Tiny never guesses a total.
#[test]
fn an_unreadable_account_leaves_the_rule_open() {
    let oos = [
        observe_open_orders(&open_orders_bytes(Some(300), 0)),
        observe_open_orders(&open_orders_bytes(None, 0)), // free slot absent
    ];
    let summary = observe_ledger(0, 500, &oos);
    // the ghost is not written: a hole in the sum is not a guessed total
    assert!(!summary.root.fields.contains_key(&solvency_ns().key(PC_OWED)));
    assert_eq!(verdict(&summary), (0, 1));
}

/// Completeness is an Observe duty: the fold sums the accounts it is handed.
/// Omit the account that would have tipped the ledger insolvent, and the
/// remaining set is honestly solvent — "Pass" means "solvent over the set
/// provided", not "the market cannot be insolvent". Enumerating every
/// open-orders account is the camera's job, not Eval's.
#[test]
fn pass_is_over_the_set_provided_not_the_whole_market() {
    let full = [
        observe_open_orders(&open_orders_bytes(Some(300), 0)),
        observe_open_orders(&open_orders_bytes(Some(300), 0)),
    ];
    assert_eq!(eval_schema(&ledger_schema(), &observe_ledger(0, 500, &full), None).fails().count(), 1);
    // drop one account: the provided set (300 ≤ 500) is solvent — honestly so
    let partial = [observe_open_orders(&open_orders_bytes(Some(300), 0))];
    assert_eq!(verdict(&observe_ledger(0, 500, &partial)), (0, 0));
}
