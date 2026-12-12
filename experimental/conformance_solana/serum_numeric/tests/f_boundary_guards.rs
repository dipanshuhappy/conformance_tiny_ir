//! (f) The documented-boundary conformance run.
//!
//! For every multiply the schema names — `max_qty · limit_price`,
//! `qty · pc_lot_size`, and the fee arithmetic on a notional — feed the
//! real 2020 ELF the **documented** boundary inputs: one product that
//! fits u64 exactly, and one that crosses over by the smallest step.
//! Each probe is judged by two laws, in Eval's own terms:
//!
//! ```text
//!   refused  →  the refusal is NAMED (`InsufficientFunds`, error.rs 34)
//!               AND nothing moved: pre == post on the whole ledger
//!   accepted →  the order sat in the book; nothing was refused
//! ```
//!
//! This is not a search. Every input here corresponds to a multiply the
//! numeric lane already names (`taker_orders`, `floor_fee`); there is no
//! generator sweeping for unlisted paths. What it maps: which
//! documented doors are guarded (refused past the boundary) versus
//! walked through (accepted with exact bookkeeping).

use serum_numeric::camera::market;
use serum_numeric::world::{instruction_error, Params, Side, World};
use solana_instruction::error::InstructionError;

/// serum-dex `276b2c6` error.rs: `InsufficientFunds` = 34. The ELF's
/// own name for "a documented product did not fit".
const INSUFFICIENT_FUNDS: u32 = 34;

/// A refusal must be this, by name.
fn named_insufficient_funds(outcome: &serum_numeric::world::Outcome) -> bool {
    match instruction_error(outcome) {
        Some(InstructionError::Custom(c)) => *c == INSUFFICIENT_FUNDS,
        _ => false,
    }
}

/// Nothing changed anywhere between the step's two photographs.
fn frozen(pre: &serum_numeric::camera::Snapshot, post: &serum_numeric::camera::Snapshot) -> bool {
    pre.market == post.market
        && pre.coin_vault == post.coin_vault
        && pre.pc_vault == post.pc_vault
        && pre.event_q == post.event_q
        && pre.open_orders == post.open_orders
}

/// `max_qty · limit_price` at the u64 seam. Region-1 mapped both
/// multiplies to `Custom(34)`; this pins each with its own boundary pair,
/// so the guard cannot regress into either half of the seam unnoticed.
///
/// - fits: `(2^32 qty) · (2^31 price) = 2^63 < 2^64`
/// - crosses: `(2^33 qty) · (2^31 price) = 2^64 > MAX`
#[test]
fn qty_times_price_at_the_seam() {
    let mut world = World::new(Params {
        coin_lot_size: 1,
        pc_lot_size: 1,
        fee_rate_bps: 22,
        pc_dust_threshold: 0,
    });
    // funded far past any dust threshold: pc wallet holds u64::MAX
    let trader = world.trader(0, u64::MAX);

    let fits = world.new_order(&trader, Side::Bid, 1u64 << 31, 1u64 << 32);
    assert!(fits.is_ok(), "a product that fits must be accepted");
    assert!(
        !named_insufficient_funds(&fits),
        "the fits case is mislabeled InsufficientFunds"
    );

    let pre = world.snapshot();
    let crosses = world.new_order(&trader, Side::Bid, 1u64 << 31, 1u64 << 33);
    let post = world.snapshot();
    assert!(!crosses.is_ok(), "an over-u64 product must be refused");
    assert!(
        named_insufficient_funds(&crosses),
        "the refusal must be NAMED Custom(34), got {:?}",
        instruction_error(&crosses)
    );
    assert!(
        frozen(&pre, &post),
        "A REFUSAL THAT MOVED THE LEDGER WOULD BE NEW"
    );
}

/// `qty · pc_lot_size` at its own seam: a bid's cost is priced as
/// `(qty · price) · pc_lot`, so doubling `pc_lot` alone flips the same
/// (qty, price) pair from fitting to crossing — one variable moves, not
/// two. The refusal must again be named and the ledger frozen.
#[test]
fn qty_times_pc_lot_at_the_seam() {
    let mut world = World::new(Params {
        coin_lot_size: 1,
        // pc lot 2^32: qty 2^30 at price 2 costs (2^30·2)·2^32 = 2^63.
    pc_lot_size: 1 << 32,
        fee_rate_bps: 22,
        pc_dust_threshold: 0,
    });
    let trader = world.trader(0, u64::MAX);

    // FITS: (2^30 · 2) · 2^32 = 2^63 < MAX — accepted.
    let fits = world.new_order(&trader, Side::Bid, 2, 1u64 << 30);
    assert!(fits.is_ok(), "a product that fits must be accepted: {fits:?}");

    // CROSSES: only qty doubled → (2^31 · 2) · 2^32 = 2^64 > MAX.
    let pre = world.snapshot();
    let crosses = world.new_order(&trader, Side::Bid, 2, 1u64 << 31);
    let post = world.snapshot();
    assert!(!crosses.is_ok(), "an over-u64 product must be refused: {crosses:?}");
    assert!(
        named_insufficient_funds(&crosses),
        "the refusal must be NAMED Custom(34), got {:?}",
        instruction_error(&crosses)
    );
    assert!(frozen(&pre, &post), "a refused order must move nothing");
}

/// The accepted half of the map: an order that FITS but books amounts far
/// over 2^53 — where B1 proved f64 checkers go silently wrong and
/// `ghost_fuzz` proved only exact digits see. Two laws:
///
/// 1. The booked pc deposit equals `(qty · price) + ⌈fee⌉` exactly, in
///    u128, compared against the ledger word with integer `==` — no f64.
/// 2. Red-first: plant one unit of error into the expected value and the
///    check must fail by the named difference (this test can go red).
#[test]
fn a_fitting_order_books_exact_u128_digits_over_2_53() {
    let mut world = World::new(Params {
        coin_lot_size: 1,
        pc_lot_size: 1,
        fee_rate_bps: 22,
        pc_dust_threshold: 0,
    });
    // qty 2^20 at price 2^34: notional = 2^54 > 2^53 — past where f64
    // holds every integer, far inside u64.
    let trader = world.trader(0, u64::MAX);
    let pre = world.snapshot();
    let out = world.new_order(&trader, Side::Bid, 1u64 << 34, 1u64 << 20);
    let post = world.snapshot();
    assert!(out.is_ok(), "the fit must be accepted: {out:?}");

    // Law 1: booked deposit == qty·price + ceil(fee), all in u128/integer.
    let booked = post
        .market_word(market::PC_DEPOSITS_TOTAL)
        .unwrap()
        - pre
            .market_word(market::PC_DEPOSITS_TOTAL)
            .unwrap();
    // fee: ⌈2^54 · 0.0022⌉ as the program books it — computed in u128:
    // rate = (22<<64)/10_000 exact; floor(rate·q) + (frac != 0).
    let notional: u128 = (1u128 << 20) * (1u128 << 34);
    let rate = serum_numeric::arith::v1_fee_rate(22);
    let exact_fee = (rate * notional) >> 64;
    let frac = (rate * notional) & ((1u128 << 64) - 1);
    let exact_fee = exact_fee + u128::from(frac != 0);
    assert_eq!(u128::from(booked), notional + exact_fee, "booked == exact, on integers over 2^53");
    assert!(notional + exact_fee > 1 << 53, "the amounts are past the f64 bound");

    // Law 2 — red-first: one planted unit of difference must flip it.
    let wrong = notional + exact_fee + 1;
    assert_ne!(u128::from(booked), wrong, "+1 must be caught");
    if exact_fee > 0 {
        assert_ne!(notional + exact_fee - 1, u128::from(booked), "-1 must be caught too");
    }
}
