//! The ghosts' arithmetic: exact integers, and the one door from an exact
//! integer into a photo.
//!
//! Every computation here is done in `u64` / `u128` — exact. What is
//! **not** always exact is the photo: an orderable number is an `f64`
//! (`Fact::Num`), and an `f64` holds every integer only up to 2^53. So a
//! ghost result goes into the photo through the same guard as the
//! `U64LeNum` camera (`solana_observe::Codec::U64LeNum`): exact, or
//! `Unknown`. Never a rounded guess.

use solana_observe::Codec;
use tiny_ir::Fact;

/// 2^53: the largest integer below which an `f64` holds every integer.
pub const F64_EXACT: u128 = 1 << 53;

/// An exact integer as an orderable photo fact: `Num` when an `f64` holds
/// it exactly, else `Unknown` — it is there; which value is not sayable.
/// Routed through `Codec::U64LeNum` so the ghost and the camera share one
/// guard.
pub fn exact_num(n: u128) -> Fact {
    match u64::try_from(n) {
        Ok(n) => Codec::U64LeNum.decode(&n.to_le_bytes()),
        Err(_) => Fact::Unknown,
    }
}

/// An exact integer as its decimal digits. Equality of canonical digits is
/// equality of integers at any size — but digits have no order
/// (`le_field` on a string Fails by law), so this is for `eq_field` only.
pub fn exact_dec(n: u128) -> Fact {
    Fact::Lit(n.to_string())
}

/// What a naive checker does: `n as f64`, whatever it rounds to. Used only
/// by tests that show the wrong verdict it leads to.
pub fn naive_num(n: u64) -> Fact {
    Fact::Num(n as f64)
}

/// Read a `u64` LE word at `offset`. `None` when the bytes are not there.
pub fn word(bytes: &[u8], offset: usize) -> Option<u64> {
    let b: [u8; 8] = bytes.get(offset..offset + 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(b))
}

// ------------------------------------------------ the v1 program's fee rule

/// serum-dex `276b2c6` `fees.rs`: rates are `U64F64` (a `u128` with 64
/// fraction bits). `fee_bps(bps) = (bps << 64) / 10_000`, truncated — a
/// hair under `bps`.
pub fn v1_fee_rate(bps: u64) -> u128 {
    (u128::from(bps) << 64) / 10_000
}

/// `FeeTier::Base.taker_fee(pc_qty)`: 22 bps, rounded **up** —
/// `floor(rate·q) + (frac(rate·q) != 0)`. The fee does not read the
/// market's `fee_rate_bps` word.
pub fn v1_taker_fee(pc_qty: u64) -> u128 {
    let exact = v1_fee_rate(22) * u128::from(pc_qty);
    (exact >> 64) + u128::from(exact as u64 != 0)
}

/// `FeeTier::Base.maker_rebate(pc_qty)`: `rebate_bps(3) = fee_bps(3) + 1`
/// (one ulp over), rounded **down**.
pub fn v1_maker_rebate(pc_qty: u64) -> u128 {
    ((v1_fee_rate(3) + 1) * u128::from(pc_qty)) >> 64
}

/// The nominal net rate of one Base-tier trade, in bps: taker 22 − maker 3.
pub const V1_NET_BPS: u128 = 19;

// ------------------------------------------------- the floor model

/// The textbook rule: `floor(notional · bps / 10_000)`, exact in `u128`
/// for every `u64` notional and `u64` bps.
pub fn floor_fee(notional: u64, bps: u64) -> u128 {
    u128::from(notional) * u128::from(bps) / 10_000
}

/// `⌊num / den⌋` and `⌈num / den⌉`, exact.
pub fn floor_ceil(num: u128, den: u128) -> (u128, u128) {
    (num / den, num.div_ceil(den))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_num_is_exact_or_unknown() {
        assert_eq!(exact_num(0), Fact::Num(0.0));
        assert_eq!(exact_num(F64_EXACT), Fact::Num(9_007_199_254_740_992.0));
        assert_eq!(exact_num(F64_EXACT + 1), Fact::Unknown);
        assert_eq!(exact_num(u128::from(u64::MAX)), Fact::Unknown);
        assert_eq!(exact_num(u128::from(u64::MAX) + 1), Fact::Unknown);
    }

    /// The naive reading is wrong just above 2^53: the next integer rounds
    /// back down, so two different integers become one number.
    #[test]
    fn naive_num_collapses_two_integers() {
        let edge = 1u64 << 53;
        assert_eq!(naive_num(edge), naive_num(edge + 1));
    }

    /// Hand-checked points of the v1 rule: 150 native → fee 1 (0.33 up),
    /// rebate 0 (0.045 down); 100 000 → fee 220, rebate 30.
    #[test]
    fn v1_fee_rule_points() {
        assert_eq!((v1_taker_fee(150), v1_maker_rebate(150)), (1, 0));
        assert_eq!((v1_taker_fee(100_000), v1_maker_rebate(100_000)), (220, 30));
        assert_eq!(v1_taker_fee(0), 0);
        // The fixed-point rate is a hair under 22 bps: at 10 000 the exact
        // product is 21.99…, so "rounded up" lands on 22 and not 23.
        assert_eq!(v1_taker_fee(10_000), 22);
    }

    #[test]
    fn floor_fee_is_exact_at_the_top() {
        assert_eq!(
            floor_fee(u64::MAX, u64::MAX),
            u128::from(u64::MAX) * u128::from(u64::MAX) / 10_000
        );
        assert_eq!(floor_ceil(7, 2), (3, 4));
        assert_eq!(floor_ceil(8, 2), (4, 4));
    }
}
