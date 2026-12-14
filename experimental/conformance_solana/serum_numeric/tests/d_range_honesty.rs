//! (d) Integer-range honesty — the headline for Tiny's design.
//!
//! An orderable number in a photo is an `f64`, exact only up to 2^53.
//! `U64LeNum` (and every ghost, through `arith::exact_num`) writes
//! `Unknown` above that: the value is there, and which one cannot be said.
//! Eval then answers Undecidable — never a Pass on a number it rounded.
//! A naive reader (`n as f64`) blesses wrong values; three demonstrations
//! below, two on real bytes. Equality survives the bound on digits
//! (`_dec`): digits are exact at any size, and have no order.

mod common;

use common::*;
use serum_demo::{market_schema, observe_market, SERUM_DEX_V1};
use serum_numeric::arith::{exact_num, naive_num, word, F64_EXACT};
use serum_numeric::camera::{market, Fill, TOKEN_AMOUNT};
use serum_numeric::ghosts::{fold_trace, snapshot_ns, snapshot_step, taker_orders};
use serum_numeric::rules::{
    books_rules, fee_step_rules, lifetime_rules, lifetime_rules_num, snapshot_pc_lot_rules,
    snapshot_rules,
};
use serum_numeric::world::{instruction_error, Params, Side, World};
use solana_instruction::error::InstructionError;
use solana_observe::{account_field, observe_account, path_field, AccountEnvelope, Codec, Codecs};
use tiny_ir::{multiple_of, Fact, Schema, ValueCtx};

const BTC_USDT: &[u8] = include_bytes!("../../serum_demo/fixtures/btc_usdt_market.bin");
const BTC_USDT_ADDRESS: &str = "8AcVjMG2LTbpkjNoyq8RwysokqZunkjy3d5JDzxC6BJa";
const MARKETS: &[u8] = include_bytes!("../fixtures/v1_markets.bin");

fn key(b58: &str) -> [u8; 32] {
    solana_address::Address::from_str_const(b58).to_bytes()
}

/// A real trade with notional 2^60 (2^20 lots at 2^40). The fee counter
/// stays under 2^53 and is **decided** exactly; the pc vault and deposit
/// counters are over it: the number rules on them are Undecidable, the
/// digit rules decide. No verdict is a guess.
#[test]
fn a_real_2_to_60_trade_is_judged_exactly_or_left_open() {
    let t = big_notional_trace();
    let m = t.at("match")[0];
    let fees = t.steps[m]
        .post
        .market_word(market::PC_FEES_ACCRUED)
        .unwrap();
    let pc_total = t.steps[m]
        .post
        .market_word(market::PC_DEPOSITS_TOTAL)
        .unwrap();
    eprintln!("fees {fees}  pc_deposits_total {pc_total}  2^53 {F64_EXACT}");
    assert!(u128::from(fees) < F64_EXACT && u128::from(pc_total) > F64_EXACT);
    assert_eq!(judge("fee", &fee_step_rules(), &t.photos[m]), PASS);

    let quiet_full = t.at("consume")[0];
    assert!(u128::from(t.steps[quiet_full].post.pc_vault_amount().unwrap()) > F64_EXACT);
    assert_eq!(
        judge("books", &books_rules(), &t.photos[quiet_full]),
        open(&["pc_vault.amount"]),
        "numbers: open; digits: decided and equal"
    );
    let l = serum_numeric::ghosts::ledger_ns();
    for (i, p) in t.photos.iter().enumerate() {
        assert_eq!(judge("lifetime digits", &lifetime_rules(), p), PASS);
        // Step 0 deposits coin only: the pc books are 0, a number.
        let expect = match i {
            0 => PASS,
            _ => open(&[&l.key("gross_pc")]),
        };
        assert_eq!(judge("lifetime numbers", &lifetime_rules_num(), p), expect);
    }
}

/// Plant the pc vault one unit off at that quiet step (1.155e18: an f64
/// step there is 256). Tiny's number rule stays open, its digit rule
/// Fails — correct. The same rule on a naive photo (`n as f64` on both
/// sides) Passes — a wrong Pass on a Known-illegal ledger.
#[test]
fn over_2_to_53_a_naive_checker_blesses_a_wrong_vault() {
    let t = big_notional_trace();
    let q = t.at("consume")[0];
    let mut steps = t.steps.clone();
    let vault = steps[q].post.pc_vault_amount().unwrap();
    plant(&mut steps[q].post.pc_vault, TOKEN_AMOUNT, vault + 1);
    let photos = fold_trace(&steps, AVG_THRESHOLD).expect("names");
    assert_eq!(
        judge("tiny", &books_rules(), &photos[q]),
        Verdict {
            fails: vec!["pc_vault.amount_dec".into()],
            undecided: vec!["pc_vault.amount".into()],
        }
    );
    let owed_key = serum_numeric::ghosts::books_ns().key("pc_owed");
    let owed_dec = match photos[q].read(&format!("{owed_key}_dec")) {
        tiny_ir::Slot::Present(tiny_ir::Partial::Scalar(tiny_ir::Atom::Str(s))) => {
            s.parse::<u64>().unwrap()
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(owed_dec, vault, "the real books owe the real vault");
    // A number-only checker: the same pc law on numbers, read naively.
    let mut numbers_only = books_rules();
    numbers_only.fields.retain(|f| f.name == "pc_vault.amount");
    assert_eq!(
        judge("tiny", &numbers_only, &photos[q]),
        open(&["pc_vault.amount"])
    );
    let naive = photos[q]
        .clone()
        .put("pc_vault.amount", naive_num(vault + 1))
        .put(&owed_key, naive_num(owed_dec));
    assert_eq!(
        judge("naive", &numbers_only, &naive),
        PASS,
        "the wrong Pass"
    );
}

/// Real mainnet (CAgAeMD7qu…, fetched 2026-12-06): `pc_deposits_total` =
/// 28 793 707 714 804 002, pc lot 10. Exact remainder 2. As an f64 it is
/// …804 000, remainder 0. Tiny's `multiple_of(10)` on the camera's number:
/// Undecidable. On a naive photo: Pass — wrong. The exact ghost: Fail.
#[test]
fn a_real_mainnet_value_over_2_to_53_is_not_rounded_into_a_pass() {
    let rec = MARKETS
        .chunks(412)
        .find(|r| {
            solana_address::Address::new_from_array(r[..32].try_into().unwrap())
                .to_string()
                .starts_with("CAgAeMD7qu")
        })
        .expect("the market is in the fixture");
    let data = &rec[32..];
    let total = word(data, market::PC_DEPOSITS_TOTAL).unwrap();
    let lot = word(data, market::PC_LOT_SIZE).unwrap();
    assert_eq!((total, lot, total % lot), (28_793_707_714_804_002, 10, 2));
    assert_eq!((total as f64) as u64 % lot, 0, "rounded, it looks aligned");

    let rule = Schema {
        name: "pc_deposits_total multipleOf pc_lot".into(),
        width: None,
        fields: vec![path_field(
            "pc_deposits_total",
            vec![multiple_of(lot as f64).unwrap()],
        )],
        rewrites: vec![],
        rest: None,
    };
    let camera = observe_account(
        &Schema {
            name: "word".into(),
            width: None,
            fields: vec![account_field(
                "pc_deposits_total",
                market::PC_DEPOSITS_TOTAL,
                8,
                vec![],
            )],
            rewrites: vec![],
            rest: None,
        },
        &[("pc_deposits_total", Codec::U64LeNum)]
            .into_iter()
            .collect::<Codecs>(),
        data,
    );
    assert_eq!(judge("tiny", &rule, &camera), open(&["pc_deposits_total"]));
    let naive = ValueCtx::default().put("pc_deposits_total", naive_num(total));
    assert_eq!(judge("naive", &rule, &naive), PASS, "the wrong Pass");
    let ghost = snapshot_step(data, ValueCtx::default());
    assert_eq!(
        judge("exact ghost", &snapshot_pc_lot_rules(), &ghost),
        fail(&[&snapshot_ns().key("pc_deposits_rem")])
    );
}

/// The real law (coin deposits are coin-lot aligned), planted over 2^53 on
/// BTC/USDT's bytes: the smallest V > 2^53 with V mod 100 ≠ 0 whose f64
/// rounding is a multiple of 100 (searched, not chosen). Naive: Pass.
/// Tiny's number: Undecidable. The exact ghost: Fail, for the named place.
#[test]
fn a_planted_misaligned_deposit_over_2_to_53_is_caught_exactly() {
    let lot = word(BTC_USDT, market::COIN_LOT_SIZE).unwrap();
    let v = ((F64_EXACT as u64)..)
        .find(|v| !v.is_multiple_of(lot) && ((*v as f64) as u64).is_multiple_of(lot))
        .expect("rounding hides a remainder somewhere above 2^53");
    eprintln!("planted coin_deposits_total {v} (f64 reads {})", v as f64);
    let mut data = BTC_USDT.to_vec();
    plant(&mut data, market::COIN_DEPOSITS_TOTAL, v);

    let rule = Schema {
        name: "coin_deposits_total multipleOf coin_lot".into(),
        width: None,
        fields: vec![path_field(
            "coin_deposits_total",
            vec![multiple_of(lot as f64).unwrap()],
        )],
        rewrites: vec![],
        rest: None,
    };
    let honest = ValueCtx::default().put(
        "coin_deposits_total",
        Codec::U64LeNum.decode(&v.to_le_bytes()),
    );
    assert_eq!(
        judge("tiny", &rule, &honest),
        open(&["coin_deposits_total"])
    );
    let naive = ValueCtx::default().put("coin_deposits_total", naive_num(v));
    assert_eq!(judge("naive", &rule, &naive), PASS, "the wrong Pass");
    let ghost = snapshot_step(&data, ValueCtx::default());
    assert_eq!(
        judge("exact ghost", &snapshot_rules(), &ghost),
        fail(&[&snapshot_ns().key("coin_deposits_rem")])
    );
}

fn judge_market(label: &str, data: &[u8]) -> Verdict {
    let env = AccountEnvelope {
        owner: key(SERUM_DEX_V1),
        lamports: 3_535_680,
        executable: false,
        rent_epoch: Some(u64::MAX),
        data: data.to_vec(),
    };
    judge(
        label,
        &market_schema().0,
        &observe_market(&env, BTC_USDT_ADDRESS),
    )
}

/// `serum_demo`'s market law `fee_rate_bps ∈ [0, 10 000]` at the edges.
/// 2^53 is a number and is decided: Fail. 2^53 + 1 and u64::MAX are
/// Unknown: Undecidable — sound, and **incomplete**: every such value is
/// surely over 10 000, and Tiny does not say so. It never says Pass.
#[test]
fn fee_rate_bps_at_u64_extremes_is_never_passed() {
    let at = market::FEE_RATE_BPS;
    let with = |v: u64| {
        let mut d = BTC_USDT.to_vec();
        plant(&mut d, at, v);
        d
    };
    assert_eq!(judge_market("10000", &with(10_000)), PASS);
    assert_eq!(
        judge_market("2^53", &with(1 << 53)),
        fail(&["fee_rate_bps"])
    );
    for v in [(1u64 << 53) + 1, u64::MAX] {
        assert_eq!(
            judge_market(&v.to_string(), &with(v)),
            open(&["fee_rate_bps"])
        );
    }
}

/// Lot sizes at the u64 extreme: the market law (`is integer`, `≥ 1`) on
/// the camera's number is Undecidable — but the ghost's arithmetic is in
/// u64 and stays exact: BTC/USDT's coin deposits mod u64::MAX are the
/// deposits themselves, not 0 → Fail, correctly.
#[test]
fn lot_size_at_u64_max_the_number_is_open_the_ghost_is_exact() {
    let mut d = BTC_USDT.to_vec();
    plant(&mut d, market::COIN_LOT_SIZE, u64::MAX);
    assert_eq!(judge_market("lot max", &d), open(&["coin_lot_size"]));
    let ghost = snapshot_step(&d, ValueCtx::default());
    let rem = snapshot_ns().key("coin_deposits_rem");
    assert_eq!(
        ghost.read(&rem),
        &tiny_ir::Slot::num(3_047_082_348_600.0)
    );
    assert_eq!(
        judge("lot max ghost", &snapshot_rules(), &ghost),
        fail(&[&rem])
    );
}

/// The program at the u64 edge, run for real: a bid whose `max_qty ·
/// limit_price` overflows u64 is refused by the ELF (`checked_mul` →
/// `InsufficientFunds`), and so is one where `· pc_lot_size` overflows.
/// The ledger does not move. Region 1: the program owns this range.
#[test]
fn the_real_program_refuses_a_notional_over_u64() {
    let mut world = World::new(Params {
        coin_lot_size: 1,
        pc_lot_size: 16,
        fee_rate_bps: 0,
        pc_dust_threshold: 100,
    });
    let taker = world.trader(0, u64::MAX);
    for (price, qty) in [(1u64 << 32, 1u64 << 32), (1 << 31, 1 << 30)] {
        let pre = world.snapshot();
        let out = world.new_order(&taker, Side::Bid, price, qty);
        // `DexErrorCode::InsufficientFunds` = 34 (serum-dex 276b2c6 error.rs).
        assert_eq!(
            instruction_error(&out),
            Some(&InstructionError::Custom(34)),
            "price {price} qty {qty}"
        );
        let post = world.snapshot();
        assert_eq!(pre.market, post.market);
        assert_eq!(pre.pc_vault, post.pc_vault);
    }
}

/// Notional = size · price at the u64 limit, through the ghost's pricing:
/// a product that fits u64 is priced (and is Unknown as a number, being
/// over 2^53); one that does not fit is not priced at all — the step
/// writes nothing rather than wrap or round.
#[test]
fn ghost_notional_near_u64_is_exact_or_unwritten() {
    let maker = |lots: u64, price: u64| Fill {
        maker: true,
        bid: false,
        native_qty_released: 0,
        native_qty_paid: lots,
        native_fee_or_rebate: 0,
        price,
    };
    let taker = Fill {
        maker: false,
        bid: true,
        native_qty_released: 0,
        native_qty_paid: 0,
        native_fee_or_rebate: 0,
        price: 0,
    };
    let fits = taker_orders(&[maker(3, u64::MAX / 3), taker], 1, 1).expect("fits");
    assert_eq!(fits[0].maker_notionals, [u64::MAX / 3 * 3]);
    assert_eq!(
        exact_num(u128::from(fits[0].maker_notionals[0])),
        Fact::Unknown
    );
    assert!(taker_orders(&[maker(3, u64::MAX / 3 + 1), taker], 1, 1).is_none());
    assert!(
        taker_orders(&[maker(2, 1 << 62), taker], 1, 2).is_none(),
        "· pc_lot overflows"
    );
}
