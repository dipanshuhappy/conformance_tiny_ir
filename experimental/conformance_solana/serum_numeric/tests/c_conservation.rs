//! (c) Whole-ledger conservation, on the real 2020 ELF.
//!
//! Two laws no single instruction can see:
//!
//! - **books == vault** (needs every open-orders account): each vault
//!   holds exactly `Σ open_orders.native_total + fees_accrued`, whenever
//!   no event is in flight. An instruction names one or two open-orders
//!   accounts, never all of them.
//! - **lifetime** (needs the history from genesis): `deposits_total +
//!   fees_accrued` (what the market counted in; in v1 a match moves the net
//!   fee from `deposits_total` to `fees_accrued`) == the vault now + every
//!   withdrawal the trace saw. Fees stay in the vault, so the brief's
//!   `Σ deposits == Σ vaults + Σ fees` is, for v1, `Σ deposits == Σ vaults
//!   + Σ withdrawals`.

mod common;

use common::*;
use serum_numeric::camera::{market, open_orders, TOKEN_AMOUNT};
use serum_numeric::ghosts::{books_ns, books_step, fold_trace, ledger_ns, naive_books_step};
use serum_numeric::rules::{books_rules, books_rules_unscoped, lifetime_rules, lifetime_rules_num};

/// Every real step: books == vault (vacuous while events are in flight),
/// and the lifetime law, on digits and on numbers.
#[test]
fn the_real_ledger_balances_at_every_step() {
    let t = small_fills_trace(22, 4);
    let mut decided = 0;
    for (s, p) in t.steps.iter().zip(&t.photos) {
        assert_eq!(judge(&s.label, &books_rules(), p), PASS);
        assert_eq!(judge(&s.label, &lifetime_rules(), p), PASS);
        assert_eq!(judge(&s.label, &lifetime_rules_num(), p), PASS);
        let quiet = serum_numeric::arith::word(&s.post.event_q, 21) == Some(0);
        decided += usize::from(quiet);
    }
    assert!(
        decided >= 5,
        "the books law decided on {decided} quiet steps"
    );
}

/// Without its scope the books law is false mid-flight: after a match the
/// net fee is already in `fees_accrued`, but the fills that pay it are
/// still events, not yet posted to any open-orders account.
#[test]
fn books_law_without_scope_fails_while_events_are_in_flight() {
    let t = small_fills_trace(22, 1);
    let m = t.at("match big")[0];
    assert_eq!(
        judge("unscoped", &books_rules_unscoped(), &t.photos[m]),
        fail(&["pc_vault.amount_dec"])
    );
    let c = t.at("consume")[0];
    assert_eq!(
        judge("unscoped", &books_rules_unscoped(), &t.photos[c]),
        PASS
    );
}

/// One instruction's view: the taker's `NewOrder` names the taker's
/// open-orders account only. The books ghost is not written, so the law
/// is Undecidable there — while the maker's deposit sits in the same vault.
/// With no history, the lifetime law is open too.
#[test]
fn one_instruction_cannot_see_the_books() {
    let t = small_fills_trace(22, 0);
    let i = t.at("new_order bid big")[0];
    // The step's own post bytes, keeping only the account it names
    // (`World::op_snapshot` is the same view of the live ledger).
    let op = serum_numeric::camera::Snapshot {
        open_orders: vec![t.steps[i].post.open_orders[1].clone()],
        all_open_orders: false,
        ..t.steps[i].post.clone()
    };
    let ctx = books_step(&op, op.photo().expect("names"));
    assert!(!ctx.root.fields.contains_key(&books_ns().key("pc_owed")));
    assert_eq!(
        judge("per-op", &books_rules(), &ctx),
        open(&[
            "coin_vault.amount",
            "pc_vault.amount",
            "coin_vault.amount_dec",
            "pc_vault.amount_dec"
        ])
    );
    assert_eq!(
        judge("per-op lifetime", &lifetime_rules(), &ctx),
        open(&[
            &ledger_ns().key("gross_coin_dec"),
            &ledger_ns().key("gross_pc_dec")
        ])
    );
}

/// Why the ghost refuses: a per-op camera that sums what it holds and
/// calls it the whole books Fails a ledger the real program left legal —
/// the maker's 30 000 coin is in the vault and in no account it named.
/// A wrong Fail, which is what "Unknown ≠ Fail" forbids.
#[test]
fn a_naive_per_op_sum_fails_a_legal_ledger() {
    let t = small_fills_trace(22, 0);
    let i = t.at("new_order bid big")[0];
    let post = &t.steps[i].post;
    assert_eq!(judge("whole", &books_rules(), &t.photos[i]), PASS);
    let op = serum_numeric::camera::Snapshot {
        open_orders: vec![post.open_orders[1].clone()],
        all_open_orders: false,
        ..post.clone()
    };
    let ctx = naive_books_step(&op, op.photo().expect("names"));
    assert_eq!(
        judge("naive per-op", &books_rules(), &ctx),
        fail(&["coin_vault.amount", "coin_vault.amount_dec"])
    );
}

/// Unbalanced local fixtures, planted on the last real step's bytes. An
/// open-orders total one over: the books law Fails on the pc vault. A fee
/// counter one over: the books law and the lifetime law Fail. A vault one
/// short: the books law Fails; the lifetime law **Passes** — the fold reads
/// every vault decrease as a withdrawal (it does not see the wallets), so a
/// vault that lost a token looks like one that paid it out. That limit is
/// the fold's, and the books law is the one that catches it.
#[test]
fn planted_unbalanced_ledgers_fail() {
    let t = small_fills_trace(22, 2);
    let last = t.steps.len() - 1;
    let l = ledger_ns();
    let pc_books = ["pc_vault.amount", "pc_vault.amount_dec"];

    let mut steps = t.steps.clone();
    let oo = &mut steps[last].post.open_orders[0];
    let v = serum_numeric::arith::word(oo, open_orders::NATIVE_PC_TOTAL).unwrap();
    plant(oo, open_orders::NATIVE_PC_TOTAL, v + 1);
    let photos = fold_trace(&steps, AVG_THRESHOLD).expect("names");
    assert_eq!(
        judge("oo+1", &books_rules(), &photos[last]),
        fail(&pc_books)
    );
    assert_eq!(judge("oo+1", &lifetime_rules(), &photos[last]), PASS);

    let mut steps = t.steps.clone();
    let fees = steps[last]
        .post
        .market_word(market::PC_FEES_ACCRUED)
        .unwrap();
    plant(
        &mut steps[last].post.market,
        market::PC_FEES_ACCRUED,
        fees + 1,
    );
    let photos = fold_trace(&steps, AVG_THRESHOLD).expect("names");
    assert_eq!(
        judge("fees+1", &books_rules(), &photos[last]),
        fail(&pc_books)
    );
    assert_eq!(
        judge("fees+1", &lifetime_rules(), &photos[last]),
        fail(&[&l.key("gross_pc_dec")])
    );

    let mut steps = t.steps.clone();
    let vault = steps[last].post.pc_vault_amount().unwrap();
    plant(&mut steps[last].post.pc_vault, TOKEN_AMOUNT, vault - 1);
    let photos = fold_trace(&steps, AVG_THRESHOLD).expect("names");
    assert_eq!(
        judge("vault-1", &books_rules(), &photos[last]),
        fail(&pc_books)
    );
    assert_eq!(judge("vault-1", &lifetime_rules(), &photos[last]), PASS);
}

/// A trace that does not start at genesis has no lifetime answer: the
/// fold does not know what was withdrawn before it looked.
#[test]
fn a_trace_from_mid_life_leaves_the_lifetime_law_open() {
    let t = small_fills_trace(22, 1);
    let from = t.at("match big")[0];
    let photos = fold_trace(&t.steps[from..], AVG_THRESHOLD).expect("names");
    let l = ledger_ns();
    for p in &photos {
        assert_eq!(
            judge("mid-life", &lifetime_rules(), p),
            open(&[&l.key("gross_coin_dec"), &l.key("gross_pc_dec")])
        );
    }
}
