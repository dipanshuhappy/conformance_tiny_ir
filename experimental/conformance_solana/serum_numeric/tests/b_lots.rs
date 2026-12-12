//! (b) Lot-size divisibility, on the real 2020 ELF.
//!
//! `NewOrder` says its size in **coin lots** (`max_qty`) and its price in
//! pc lots per coin lot: the program computes every native coin amount as
//! `lots · coin_lot_size`. A coin size that is not a whole number of lots
//! cannot be said to it — region 1, enforced by construction. The rule
//! still holds the program to it (every booked fill, every coin deposit,
//! the coin vault), and a planted fixture shows the rule goes red.
//!
//! The pc side is not lot-aligned, and Tiny says so on real bytes: a bid
//! deposits `lots · price · pc_lot + taker_fee`, and the fee is native.

mod common;

use common::*;
use serum_numeric::camera::{market, TOKEN_AMOUNT};
use serum_numeric::ghosts::{deposit_ns, fold_trace};
use serum_numeric::rules::{coin_lot_rules, pc_lot_rules};
use serum_numeric::world::{instruction_error, Params, Side, World};

/// Every real step: each booked fill's coin size, each coin deposit and
/// the coin vault are whole numbers of coin lots.
#[test]
fn coin_lot_alignment_holds_on_every_real_step() {
    let t = small_fills_trace(22, 4);
    for (s, p) in t.steps.iter().zip(&t.photos) {
        assert_eq!(judge(&s.label, &coin_lot_rules(), p), PASS);
    }
}

/// The instruction cannot say a misaligned size. `max_qty = 0` is refused
/// by the ELF (`NonZeroU64`); every size it accepts lands as
/// `lots · coin_lot_size` — here with the odd lot size 9 999 that two
/// mainnet markets use.
#[test]
fn the_instruction_cannot_say_a_misaligned_coin_size() {
    let mut world = World::new(Params {
        coin_lot_size: 9_999,
        pc_lot_size: 10,
        fee_rate_bps: 0,
        pc_dust_threshold: 100,
    });
    let maker = world.trader(u64::MAX / 2, 0);
    let zero = world.step("ask 0 lots", |w| w.new_order(&maker, Side::Ask, 100, 0));
    assert!(!zero.ok, "max_qty = 0 is refused");
    let mut steps = vec![zero];
    for lots in [1u64, 7, 13, 99, 1_000_003] {
        steps.push(world.step(&format!("ask {lots} lots"), |w| {
            w.new_order(&maker, Side::Ask, 100 + lots, lots)
        }));
    }
    assert!(steps[1..].iter().all(|s| s.ok));
    let photos = fold_trace(&steps, AVG_THRESHOLD).expect("names");
    for (s, p) in steps.iter().zip(&photos).skip(1) {
        let delta = s.post.market_word(market::COIN_DEPOSITS_TOTAL).unwrap()
            - s.pre.market_word(market::COIN_DEPOSITS_TOTAL).unwrap();
        eprintln!("{}: coin deposit {delta}", s.label);
        assert_eq!(judge(&s.label, &coin_lot_rules(), p), PASS);
    }
    // The ELF's unpack refuses `NonZeroU64::new(0)`: InvalidArgument.
    let refused = world.new_order(&maker, Side::Ask, 100, 0);
    assert_eq!(
        instruction_error(&refused),
        Some(&solana_instruction::error::InstructionError::InvalidArgument)
    );
}

/// Planted on a real step's bytes: a coin deposit one native unit off, and
/// a coin vault one unit off. Tiny Fails each for its named ghost.
#[test]
fn planted_misaligned_coin_amounts_fail() {
    let t = small_fills_trace(22, 0);
    let ask = t.at("new_order ask")[0];
    let d = deposit_ns();

    let mut steps = t.steps.clone();
    let total = steps[ask]
        .post
        .market_word(market::COIN_DEPOSITS_TOTAL)
        .unwrap();
    plant(
        &mut steps[ask].post.market,
        market::COIN_DEPOSITS_TOTAL,
        total + 1,
    );
    let photos = fold_trace(&steps, AVG_THRESHOLD).expect("names");
    assert_eq!(
        judge("planted deposit", &coin_lot_rules(), &photos[ask]),
        fail(&[&d.key("coin_deposit_rem")])
    );

    let mut steps = t.steps.clone();
    let vault = steps[ask].post.coin_vault_amount().unwrap();
    plant(&mut steps[ask].post.coin_vault, TOKEN_AMOUNT, vault + 1);
    let photos = fold_trace(&steps, AVG_THRESHOLD).expect("names");
    assert_eq!(
        judge("planted vault", &coin_lot_rules(), &photos[ask]),
        fail(&[&d.key("coin_vault_rem")])
    );
}

/// Candidate "a pc deposit is pc-lot aligned": the real 1-lot bid deposits
/// 1 000 + taker fee 3 = 1 003, and Tiny Fails it. The big bid deposits
/// 100 000 + 220 = 100 220, which happens to be aligned: Pass. Not a law.
#[test]
fn pc_deposits_are_not_pc_lot_aligned_on_the_real_program() {
    let t = small_fills_trace(22, 2);
    let d = deposit_ns();
    let big = t.at("new_order bid big")[0];
    assert_eq!(judge("big bid", &pc_lot_rules(), &t.photos[big]), PASS);
    for i in t.at("new_order bid small") {
        let s = &t.steps[i];
        let delta = s.post.market_word(market::PC_DEPOSITS_TOTAL).unwrap()
            - s.pre.market_word(market::PC_DEPOSITS_TOTAL).unwrap();
        assert_eq!(delta, 1_003, "1 lot · 100 · 10 + ceil(2.2)");
        assert_eq!(
            judge(&s.label, &pc_lot_rules(), &t.photos[i]),
            fail(&[&d.key("pc_deposit_rem")])
        );
    }
}
