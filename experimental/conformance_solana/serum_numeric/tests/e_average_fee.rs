//! (e) Lifetime average fee, on the real 2020 ELF.
//!
//! Rule: the lifetime average net fee per filled taker order is at least
//! `AVG_THRESHOLD` (50) — the fold writes `min_fees = 50 · taker_orders`;
//! Eval compares the market's own counter to it. An aggregate (region 2).
//!
//! Trace: one big fill (net fee 190), then 1-lot fills (net fee 3 each).
//! Every operation is individually fine — booked exactly per the v1 rule,
//! and it charged a fee. The running average is 190, 96.5, 65.3, 49.75…:
//! it falls below 50 at the fourth filled order.

mod common;

use common::*;
use serum_numeric::rules::{avg_fee_rules, fee_step_rules};

#[test]
fn every_op_is_fine_but_the_lifetime_average_falls_below_threshold() {
    let t = small_fills_trace(22, 5);
    let mut first_fail = None;
    for (n, i) in t.at("match").into_iter().enumerate() {
        let label = &t.steps[i].label;
        assert_eq!(
            judge(label, &fee_step_rules(), &t.photos[i]),
            PASS,
            "per op"
        );
        let avg = judge(label, &avg_fee_rules(AVG_THRESHOLD), &t.photos[i]);
        if avg != PASS {
            assert_eq!(avg, fail(&["market.pc_fees_accrued"]));
            first_fail.get_or_insert(n);
        } else {
            assert!(
                first_fail.is_none(),
                "once below, a 3-fee fill never lifts it back"
            );
        }
    }
    assert_eq!(first_fail, Some(3), "the 4th filled taker order");
}

/// Two small fills keep the average at 65.3: Pass all the way.
#[test]
fn a_trace_above_the_threshold_passes() {
    let t = small_fills_trace(22, 2);
    for (s, p) in t.steps.iter().zip(&t.photos) {
        assert_eq!(judge(&s.label, &avg_fee_rules(AVG_THRESHOLD), p), PASS);
    }
}

/// A rule under another threshold is another ghost namespace: the fold
/// wrote 50's, so 3's rule has nothing to read and stays open — never
/// read against the wrong threshold.
#[test]
fn another_threshold_is_another_rule() {
    let t = small_fills_trace(22, 1);
    let i = t.at("match big")[0];
    let v = judge("t=3", &avg_fee_rules(3), &t.photos[i]);
    assert!(
        v.fails.is_empty() && v.undecided == ["market.pc_fees_accrued"],
        "{v:?}"
    );
}
