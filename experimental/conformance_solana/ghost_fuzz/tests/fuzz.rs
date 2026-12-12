//! A tiny deterministic fuzzer drives thousands of inputs through the mock
//! programs; Tiny's ghost oracle must flag an input **iff** the program truly
//! diverged from exact arithmetic — no false alarm, no miss.

use ghost_fuzz::{
    flags, notional_schema, notional_txn, notional_u64_wrap, withdraw_correct, withdraw_drain,
    withdraw_schema, withdraw_txn,
};

/// xorshift64* — a reproducible PRNG, no dependency.
struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    /// A value of random magnitude: pick a bit-width 1..=64, then a value in
    /// it. This aims the fuzzer across scales, so products straddle u64::MAX —
    /// the overflow boundary the schema's multiply points at.
    fn magnitude(&mut self) -> u64 {
        let bits = (self.next() % 64) as u32 + 1;
        let mask = if bits == 64 { u64::MAX } else { (1u64 << bits) - 1 };
        self.next() & mask
    }
}

const N: usize = 20_000;

/// A correct program never drains; the planted drain is caught on every
/// withdraw that actually moves money.
#[test]
fn the_ghost_catches_the_drain_and_never_false_alarms() {
    let mut rng = Rng::new(0xDEAD_BEEF);
    let (mut correct_flags, mut drain_flags, mut moved) = (0usize, 0usize, 0usize);
    for _ in 0..N {
        let pre = rng.magnitude();
        let amount = if pre == 0 { 0 } else { rng.next() % (pre + 1) }; // 0..=pre
        if amount > 0 {
            moved += 1;
        }
        if flags(&withdraw_schema(), &withdraw_txn(pre, amount, withdraw_correct)) {
            correct_flags += 1;
        }
        let drained = flags(&withdraw_schema(), &withdraw_txn(pre, amount, withdraw_drain));
        if drained {
            drain_flags += 1;
        }
        // the drain program's output diverges iff it actually failed to move:
        // post stays `pre`, which is wrong exactly when amount > 0.
        assert_eq!(drained, amount > 0, "pre={pre} amount={amount}");
    }
    assert_eq!(correct_flags, 0, "the correct program is never flagged");
    assert_eq!(drain_flags, moved, "every real withdraw is caught as a drain");
    assert!(moved > N / 2, "the fuzzer exercised real withdrawals: {moved}");
    println!("drain: {N} inputs, correct 0 flags, drain caught {drain_flags}/{moved} real moves");
}

/// The overflow oracle: Tiny flags the u64-wrapping program's output on an
/// input **iff** size*price actually overflows u64 — exactly, over 20k inputs.
#[test]
fn the_ghost_flags_exactly_the_overflow_inputs() {
    let mut rng = Rng::new(0x1234_5678_9ABC_DEF0);
    let (mut overflow, mut flagged) = (0usize, 0usize);
    for _ in 0..N {
        let size = rng.magnitude();
        let price = rng.magnitude();
        let truly_overflows = (size as u128) * (price as u128) > u64::MAX as u128;
        if truly_overflows {
            overflow += 1;
        }
        let tiny = flags(&notional_schema(), &notional_txn(size, price, notional_u64_wrap));
        if tiny {
            flagged += 1;
        }
        // the heart of it: Tiny's verdict == whether the program really wrapped.
        assert_eq!(
            tiny, truly_overflows,
            "size={size} price={price}: oracle must match real overflow"
        );
    }
    assert_eq!(flagged, overflow, "no false alarm, no miss");
    assert!(overflow > 100, "the fuzzer found overflow inputs: {overflow}");
    assert!(overflow < N, "and non-overflow inputs too: {}", N - overflow);
    println!("overflow: {N} inputs, {overflow} truly wrap, Tiny flagged exactly those");
}

/// The wrap is invisible to a naive f64 oracle — and that is the point of the
/// exact (decimal-string) ghost. A near-boundary product the u64 program
/// wraps to a *small* number is caught; a hand-check confirms the arithmetic.
#[test]
fn a_concrete_boundary_case() {
    // 2^63 * 4 = 2^65 → wraps to 0 in u64; exact u128 says 36893488147419103232.
    let size = 1u64 << 63;
    let price = 4u64;
    assert_eq!(notional_u64_wrap(size, price), 0, "u64 wraps 2^65 to 0");
    assert!(
        flags(&notional_schema(), &notional_txn(size, price, notional_u64_wrap)),
        "exact ghost (u128) catches the wrap the program hid as 0"
    );
    // and a product that fits is not flagged.
    assert!(!flags(&notional_schema(), &notional_txn(1_000_000, 1_000_000, notional_u64_wrap)));
}
