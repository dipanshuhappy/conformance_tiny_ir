//! (a) Rounding conservation, on the real 2020 ELF.
//!
//! What the v1 program books per taker order (`fees.rs`, Base tier): a
//! taker fee of 22 bps rounded **up**, minus a maker rebate of 3 bps
//! rounded **down** per maker fill. The market's `fee_rate_bps` word is not
//! read. The ghosts recompute that from the fills in the event queue; the
//! fold carries the exact (unrounded) nominal total `19 · Σnotional / 10⁴`.
//!
//! Region 1 (per op): each `MatchOrders` books exactly the rule — Pass on
//! every real step. Region 2 (aggregate): the rounding residue is one-sided
//! (always in the exchange's favour) and grows with the number of fills;
//! no single step can see it. Tiny Fails the "rounded once" candidate as
//! soon as residue accumulates, and Passes the "bounded per rounding" law.

mod common;

use common::*;
use serum_numeric::camera::market;
use serum_numeric::ghosts::{fold_trace, ledger_ns};
use serum_numeric::rules::{
    bounded_rounding_rules, fee_step_rules, floor_model_rules, tight_rounding_rules,
};

fn booked(t: &Trace, i: usize) -> u64 {
    t.steps[i]
        .post
        .market_word(market::PC_FEES_ACCRUED)
        .expect("fee word")
}

/// Per op: every real `MatchOrders` booked exactly what the v1 rule says
/// for the fills it pushed — on numbers and on digits.
#[test]
fn per_op_fee_rule_passes_on_every_real_match() {
    let t = small_fills_trace(22, 6);
    let matches = t.at("match");
    assert_eq!(matches.len(), 7);
    for i in matches {
        assert_eq!(
            judge(&t.steps[i].label, &fee_step_rules(), &t.photos[i]),
            PASS
        );
    }
}

/// The textbook `floor(notional · fee_rate_bps / 10⁴)` with the market's
/// own word is not the v1 rule: Tiny Fails it on every real match, on the
/// booked-fee field. (big fill: floor(100 000 · 22 / 10⁴) = 220; booked
/// 220 − 30 rebate = 190.)
#[test]
fn floor_model_fails_on_every_real_match() {
    let t = small_fills_trace(22, 3);
    for i in t.at("match") {
        assert_eq!(
            judge(&t.steps[i].label, &floor_model_rules(), &t.photos[i]),
            fail(&["market.pc_fees_accrued"])
        );
    }
    assert_eq!(booked(&t, t.at("match big")[0]), 190);
}

/// The real ELF does not read `fee_rate_bps`: the same trace on markets
/// initialized with 0, 22 and 10 000 books the same fees, step for step.
#[test]
fn market_fee_rate_bps_does_not_change_booked_fees() {
    let runs: Vec<Vec<u64>> = [0u16, 22, 10_000]
        .iter()
        .map(|&bps| {
            let t = small_fills_trace(bps, 3);
            (0..t.steps.len()).map(|i| booked(&t, i)).collect()
        })
        .collect();
    assert_eq!(runs[0], runs[1]);
    assert_eq!(runs[1], runs[2]);
}

/// The headline for (a). Booked total vs exact total after each match:
/// big fill 190 vs 190.0; each 1-lot fill books 3 (2.2 up, 0.3 rebate down
/// to 0) against an exact 1.9. The residue grows by 1.1 per small fill.
/// Every per-op check passed (test above); Tiny Fails the "rounded once"
/// candidate from the first small fill on, and Passes the bounded law.
#[test]
fn rounding_residue_grows_and_tiny_reports_it() {
    let t = small_fills_trace(22, 6);
    let l = ledger_ns();
    let mut last_gap = -1.0;
    for (n, i) in t.at("match").into_iter().enumerate() {
        let lo = num(&t.photos[i], &l.key("exact_net_floor")).expect("exact floor");
        let gap = booked(&t, i) as f64 - lo;
        eprintln!(
            "{}: booked {} exact_floor {lo} gap {gap}",
            t.steps[i].label,
            booked(&t, i)
        );
        assert!(gap > last_gap || n == 0, "the residue grows");
        last_gap = gap;
        let tight = judge("tight", &tight_rounding_rules(), &t.photos[i]);
        match n {
            0 => assert_eq!(tight, PASS, "one big fill: rounded once is right"),
            _ => assert_eq!(tight, fail(&["market.pc_fees_accrued"])),
        }
        assert_eq!(
            judge("bounded", &bounded_rounding_rules(), &t.photos[i]),
            PASS
        );
    }
    assert!(last_gap >= 6.0, "6 small fills leave >= 6 units of residue");
}

/// A trace with no small fills never accumulates residue: the candidate
/// is not a rule that always fails.
#[test]
fn one_fill_has_no_accumulated_residue() {
    let t = small_fills_trace(22, 0);
    for (i, p) in t.photos.iter().enumerate() {
        assert_eq!(judge(&t.steps[i].label, &tight_rounding_rules(), p), PASS);
    }
}

/// The bounded law goes red: plant a booked total one unit over the
/// bound, or one under the exact floor, in the last real step.
#[test]
fn planted_fee_totals_outside_the_bound_fail() {
    let t = small_fills_trace(22, 3);
    let last = t.steps.len() - 1;
    let l = ledger_ns();
    let bound = num(&t.photos[last], &l.key("residue_bound")).expect("bound") as u64;
    let floor = num(&t.photos[last], &l.key("exact_net_floor")).expect("floor") as u64;
    for planted in [bound + 1, floor - 1] {
        let mut steps = t.steps.clone();
        plant(
            &mut steps[last].post.market,
            market::PC_FEES_ACCRUED,
            planted,
        );
        let photos = fold_trace(&steps, AVG_THRESHOLD).expect("names");
        assert_eq!(
            judge("planted", &bounded_rounding_rules(), &photos[last]),
            fail(&["market.pc_fees_accrued"]),
            "booked {planted}"
        );
    }
}
