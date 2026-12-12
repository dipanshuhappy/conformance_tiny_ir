//! Computed facts. Each step reads **bytes** (a `Snapshot`), computes in
//! exact integers, and writes ghosts under its own writer-derived
//! namespace. Eval only compares. A step that cannot compute a member —
//! a lot size of 0, a coin amount that is not a whole number of lots, a
//! history it did not see, open-orders accounts it does not hold — writes
//! nothing for it, and the rule on it stays open.
//!
//! Template: `serum_demo::vault_signer_step` (one derived value, compared
//! by an ordinary `eq_field`).

use tiny_ir::{Fact, GhostNs, ValueCtx};

use crate::arith::{
    exact_dec, exact_num, floor_ceil, floor_fee, v1_maker_rebate, v1_taker_fee, word, V1_NET_BPS,
};
use crate::camera::{event_seq, fills_between, market, open_orders, Fill, Snapshot};

/// Write an exact integer twice: `member` (orderable, or `Unknown` above
/// 2^53) and `member_dec` (digits, exact at any size).
fn both(ctx: ValueCtx, ns: &GhostNs, member: &str, n: u128) -> ValueCtx {
    ctx.ghost(ns, member, exact_num(n))
        .ghost(ns, &format!("{member}_dec"), exact_dec(n))
}

fn opt_both(ctx: ValueCtx, ns: &GhostNs, member: &str, n: Option<u128>) -> ValueCtx {
    match n {
        Some(n) => both(ctx, ns, member, n),
        None => ctx,
    }
}

// ------------------------------------------------------------ fee step

/// The fee step of one `MatchOrders`. Members: `expected_pc_fees(_dec)`,
/// `floor_model_pc_fees`, `step_fee_floor`, `notional`, `taker_orders`,
/// `maker_fills`, `fill_coin_rem`.
pub fn fee_ns() -> GhostNs {
    GhostNs::derive("serum_numeric:v1 match fee step, FeeTier::Base, fills from the event queue")
}

/// One taker order's fills, in the order the ELF pushed them: its maker
/// fills, then its own taker fill.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TakerOrder {
    pub maker_notionals: Vec<u64>,
    pub booked_taker_fee: u64,
}

/// Group a step's fills into taker orders, and price each maker fill:
/// `notional = coin_native / coin_lot · price · pc_lot` (the ELF's
/// `trade_qty · trade_price · pc_lot_size`). `None` when a maker's coin
/// amount is not a whole number of lots, the lot size is 0, or a product
/// leaves `u64` — the step cannot price it, and does not guess.
pub fn taker_orders(fills: &[Fill], coin_lot: u64, pc_lot: u64) -> Option<Vec<TakerOrder>> {
    let mut orders = Vec::new();
    let mut current = TakerOrder::default();
    for f in fills {
        if f.maker {
            let coin = f.coin_native();
            if coin_lot == 0 || coin % coin_lot != 0 {
                return None;
            }
            let n = (coin / coin_lot)
                .checked_mul(f.price)?
                .checked_mul(pc_lot)?;
            current.maker_notionals.push(n);
        } else {
            current.booked_taker_fee = f.native_fee_or_rebate;
            orders.push(std::mem::take(&mut current));
        }
    }
    Some(orders)
}

/// The fee step: read the fills this step pushed, recompute what the v1
/// rule books for them, and write `pre.pc_fees_accrued + that`.
pub fn fee_step(pre: &Snapshot, post: &Snapshot, ctx: ValueCtx) -> ValueCtx {
    let ns = fee_ns();
    let (Some(from), Some(to)) = (event_seq(&pre.event_q), event_seq(&post.event_q)) else {
        return ctx;
    };
    let fills = fills_between(&post.event_q, from, to);
    let (Some(coin_lot), Some(pc_lot), Some(bps), Some(fees_before)) = (
        post.market_word(market::COIN_LOT_SIZE),
        post.market_word(market::PC_LOT_SIZE),
        post.market_word(market::FEE_RATE_BPS),
        pre.market_word(market::PC_FEES_ACCRUED),
    ) else {
        return ctx;
    };
    // Lot alignment of every booked coin size: one remainder per fill.
    let ctx = match coin_lot {
        0 => ctx,
        lot => ctx.ghost(
            &ns,
            "fill_coin_rem",
            Fact::Array(
                fills
                    .iter()
                    .map(|f| exact_num(u128::from(f.coin_native() % lot)))
                    .collect(),
            ),
        ),
    };
    let Some(orders) = taker_orders(&fills, coin_lot, pc_lot) else {
        return ctx;
    };
    let mut v1_net: u128 = 0;
    let mut floor_model: u128 = 0;
    let mut notional: u128 = 0;
    let mut maker_fills: u128 = 0;
    for o in &orders {
        let n: u128 = o.maker_notionals.iter().map(|&n| u128::from(n)).sum();
        let Ok(n64) = u64::try_from(n) else {
            return ctx;
        };
        let rebates: u128 = o.maker_notionals.iter().map(|&n| v1_maker_rebate(n)).sum();
        let Some(net) = v1_taker_fee(n64).checked_sub(rebates) else {
            return ctx;
        };
        v1_net += net;
        floor_model += floor_fee(n64, bps);
        notional += n;
        maker_fills += o.maker_notionals.len() as u128;
    }
    let before = u128::from(fees_before);
    let ctx = both(ctx, &ns, "expected_pc_fees", before + v1_net);
    let ctx = both(ctx, &ns, "floor_model_pc_fees", before + floor_model);
    // "This step charged a fee": the lowest a charging step can leave.
    let ctx = match orders.is_empty() {
        true => ctx,
        false => ctx.ghost(&ns, "step_fee_floor", exact_num(before + 1)),
    };
    let ctx = ctx.ghost(&ns, "notional", exact_num(notional));
    let ctx = ctx.ghost(&ns, "taker_orders", exact_num(orders.len() as u128));
    ctx.ghost(&ns, "maker_fills", exact_num(maker_fills))
}

// -------------------------------------------------------- deposit step

/// Lot alignment of what one `NewOrder` deposited. Members:
/// `coin_deposit_rem`, `pc_deposit_rem`, `coin_vault_rem`.
pub fn deposit_ns() -> GhostNs {
    GhostNs::derive("serum_numeric:v1 deposit lot remainder step")
}

/// `Δdeposits_total mod lot`, per side, when the word did not go down
/// (a deposit); and the coin vault's balance mod the coin lot.
pub fn deposit_step(pre: &Snapshot, post: &Snapshot, ctx: ValueCtx) -> ValueCtx {
    let ns = deposit_ns();
    let rem = |total: usize, lot: usize| -> Option<u128> {
        let (a, b, lot) = (
            pre.market_word(total)?,
            post.market_word(total)?,
            post.market_word(lot)?,
        );
        (lot != 0 && b >= a).then(|| u128::from((b - a) % lot))
    };
    let coin = rem(market::COIN_DEPOSITS_TOTAL, market::COIN_LOT_SIZE);
    let pc = rem(market::PC_DEPOSITS_TOTAL, market::PC_LOT_SIZE);
    let vault = (|| {
        let lot = post.market_word(market::COIN_LOT_SIZE)?;
        let amount = post.coin_vault_amount()?;
        (lot != 0).then(|| u128::from(amount % lot))
    })();
    let mut ctx = ctx;
    for (member, n) in [
        ("coin_deposit_rem", coin),
        ("pc_deposit_rem", pc),
        ("coin_vault_rem", vault),
    ] {
        if let Some(n) = n {
            ctx = ctx.ghost(&ns, member, exact_num(n));
        }
    }
    ctx
}

// ---------------------------------------------------------- books step

/// What the market owes, from **every** open-orders account:
/// `coin_owed = Σ native_coin_total + coin_fees_accrued`, and the pc
/// side alike. Members: `coin_owed(_dec)`, `pc_owed(_dec)`.
pub fn books_ns() -> GhostNs {
    GhostNs::derive("serum_numeric:v1 books: sum of every open-orders total plus fees")
}

/// Written only when the snapshot holds every open-orders account. A
/// one-instruction photo names one or two: the sum of those is not the
/// sum, and writing it would put a value in the photo that the real
/// ledger's box does not hold.
pub fn books_step(snap: &Snapshot, ctx: ValueCtx) -> ValueCtx {
    if !snap.all_open_orders {
        return ctx;
    }
    let ns = books_ns();
    let sum = |at: usize| -> Option<u128> {
        snap.open_orders
            .iter()
            .map(|oo| word(oo, at).map(u128::from))
            .sum()
    };
    let coin = (|| {
        Some(
            sum(open_orders::NATIVE_COIN_TOTAL)?
                + u128::from(snap.market_word(market::COIN_FEES_ACCRUED)?),
        )
    })();
    let pc = (|| {
        Some(
            sum(open_orders::NATIVE_PC_TOTAL)?
                + u128::from(snap.market_word(market::PC_FEES_ACCRUED)?),
        )
    })();
    let ctx = opt_both(ctx, &ns, "coin_owed", coin);
    opt_both(ctx, &ns, "pc_owed", pc)
}

/// The deliberately wrong camera: sums the open-orders accounts it holds
/// and writes the sum **as if** it were every account. Tests use it to
/// show the wrong verdict a per-instruction view produces.
pub fn naive_books_step(snap: &Snapshot, ctx: ValueCtx) -> ValueCtx {
    books_step(
        &Snapshot {
            all_open_orders: true,
            ..snap.clone()
        },
        ctx,
    )
}

// --------------------------------------------------------- ledger fold

/// The trace fold: history only a sequence holds. Members, on each
/// step's photo (the running value up to and including that step):
///
/// - lifetime conservation, per side: `gross_<side>` =
///   `deposits_total + fees_accrued` (the market's own count of what came
///   in), and `vault_plus_withdrawn_<side>` = the vault now plus every
///   decrease of the vault the fold saw — both `(_dec)`;
/// - rounding: `exact_net_floor` / `exact_net_ceil` =
///   `fees_at_start + ⌊/⌈ 19 · Σnotional / 10 000 ⌋/⌉` (the unrounded
///   nominal Base-tier net fee, rounded once at the end), and
///   `residue_bound` = `exact_net_floor + takers + maker_fills + 1` (each
///   taker order's round-up and each maker's round-down moves the booked
///   total by under one unit; `+1` covers the final floor and the
///   fixed-point rates' 2^-64 error).
pub fn ledger_ns() -> GhostNs {
    GhostNs::derive("serum_numeric:v1 ledger fold from genesis: conservation and rounding residue")
}

/// The lifetime-average-fee fold: `min_fees` = `fees_at_start +
/// threshold · taker_orders` — "the lifetime average net fee per filled
/// taker order is at least `threshold`", stated without a division.
pub fn avg_fee_ns(threshold: u64) -> GhostNs {
    GhostNs::derive(&format!(
        "serum_numeric:v1 lifetime average fee per taker order >= {threshold}"
    ))
}

/// Is this the ledger of a market that has not yet seen a deposit? Only
/// then does the fold know the history before its first step is empty.
fn is_genesis(s: &Snapshot) -> bool {
    let zero = |at| s.market_word(at) == Some(0);
    zero(market::COIN_DEPOSITS_TOTAL)
        && zero(market::PC_DEPOSITS_TOTAL)
        && zero(market::COIN_FEES_ACCRUED)
        && zero(market::PC_FEES_ACCRUED)
        && s.coin_vault_amount() == Some(0)
        && s.pc_vault_amount() == Some(0)
}

/// One photo per step: the post snapshot, its fee / deposit / books
/// ghosts, and the running fold members. `Err` is wiring.
pub fn fold_trace(
    steps: &[crate::world::Step],
    avg_threshold: u64,
) -> Result<Vec<ValueCtx>, String> {
    let ledger = ledger_ns();
    let avg = avg_fee_ns(avg_threshold);
    let genesis = steps.first().is_some_and(|s| is_genesis(&s.pre));
    let fees_at_start = steps
        .first()
        .and_then(|s| s.pre.market_word(market::PC_FEES_ACCRUED))
        .map(u128::from);
    let mut withdrawn: [u128; 2] = [0, 0];
    let (mut notional, mut takers, mut makers) = (0u128, 0u128, 0u128);
    let mut priced = true;
    let mut photos = Vec::new();
    for s in steps {
        for (side, pre, post) in [
            (0, s.pre.coin_vault_amount(), s.post.coin_vault_amount()),
            (1, s.pre.pc_vault_amount(), s.post.pc_vault_amount()),
        ] {
            if let (Some(a), Some(b)) = (pre, post) {
                withdrawn[side] += u128::from(a.saturating_sub(b));
            }
        }
        let fills = match (event_seq(&s.pre.event_q), event_seq(&s.post.event_q)) {
            (Some(a), Some(b)) => fills_between(&s.post.event_q, a, b),
            _ => vec![],
        };
        let lots = (
            s.post.market_word(market::COIN_LOT_SIZE),
            s.post.market_word(market::PC_LOT_SIZE),
        );
        match lots {
            (Some(c), Some(p)) => match taker_orders(&fills, c, p) {
                Some(orders) => {
                    for o in &orders {
                        notional += o
                            .maker_notionals
                            .iter()
                            .map(|&n| u128::from(n))
                            .sum::<u128>();
                        makers += o.maker_notionals.len() as u128;
                        takers += 1;
                    }
                }
                None => priced = false,
            },
            _ => priced = false,
        }

        let mut ctx = s.post.photo()?;
        ctx = fee_step(&s.pre, &s.post, ctx);
        ctx = deposit_step(&s.pre, &s.post, ctx);
        ctx = books_step(&s.post, ctx);
        if genesis {
            let m = |at| s.post.market_word(at).map(u128::from);
            let gross_coin =
                (|| Some(m(market::COIN_DEPOSITS_TOTAL)? + m(market::COIN_FEES_ACCRUED)?))();
            let gross_pc = (|| Some(m(market::PC_DEPOSITS_TOTAL)? + m(market::PC_FEES_ACCRUED)?))();
            ctx = opt_both(ctx, &ledger, "gross_coin", gross_coin);
            ctx = opt_both(ctx, &ledger, "gross_pc", gross_pc);
            let vpw = |v: Option<u64>, side: usize| v.map(|v| u128::from(v) + withdrawn[side]);
            ctx = opt_both(
                ctx,
                &ledger,
                "vault_plus_withdrawn_coin",
                vpw(s.post.coin_vault_amount(), 0),
            );
            ctx = opt_both(
                ctx,
                &ledger,
                "vault_plus_withdrawn_pc",
                vpw(s.post.pc_vault_amount(), 1),
            );
        }
        if let (true, Some(start)) = (priced, fees_at_start) {
            let (lo, hi) = floor_ceil(V1_NET_BPS * notional, 10_000);
            ctx = ctx
                .ghost(&ledger, "exact_net_floor", exact_num(start + lo))
                .ghost(&ledger, "exact_net_ceil", exact_num(start + hi))
                .ghost(
                    &ledger,
                    "residue_bound",
                    exact_num(start + lo + takers + makers + 1),
                )
                .ghost(
                    &avg,
                    "min_fees",
                    exact_num(start + u128::from(avg_threshold) * takers),
                );
        }
        photos.push(ctx);
    }
    Ok(photos)
}

// ------------------------------------------------------ snapshot step

/// Laws a single snapshot can carry (mainnet fixtures: no trace, no
/// open-orders accounts). Members: `coin_deposits_rem`,
/// `pc_deposits_rem`, `coin_credited(_dec)`, `pc_credited(_dec)`.
pub fn snapshot_ns() -> GhostNs {
    GhostNs::derive("serum_numeric:v1 market snapshot: lot remainders and credited totals")
}

/// From one market's bytes: `deposits_total mod lot` per side (nothing
/// for a lot of 0), and `deposits_total + fees_accrued` per side.
pub fn snapshot_step(market_bytes: &[u8], ctx: ValueCtx) -> ValueCtx {
    let ns = snapshot_ns();
    let w = |at| word(market_bytes, at);
    let rem = |total, lot| -> Option<u128> {
        let (t, l) = (w(total)?, w(lot)?);
        (l != 0).then(|| u128::from(t % l))
    };
    let credited =
        |total, fees| -> Option<u128> { Some(u128::from(w(total)?) + u128::from(w(fees)?)) };
    let mut ctx = ctx;
    for (member, n) in [
        (
            "coin_deposits_rem",
            rem(market::COIN_DEPOSITS_TOTAL, market::COIN_LOT_SIZE),
        ),
        (
            "pc_deposits_rem",
            rem(market::PC_DEPOSITS_TOTAL, market::PC_LOT_SIZE),
        ),
    ] {
        if let Some(n) = n {
            ctx = ctx.ghost(&ns, member, exact_num(n));
        }
    }
    let ctx = opt_both(
        ctx,
        &ns,
        "coin_credited",
        credited(market::COIN_DEPOSITS_TOTAL, market::COIN_FEES_ACCRUED),
    );
    opt_both(
        ctx,
        &ns,
        "pc_credited",
        credited(market::PC_DEPOSITS_TOTAL, market::PC_FEES_ACCRUED),
    )
}
