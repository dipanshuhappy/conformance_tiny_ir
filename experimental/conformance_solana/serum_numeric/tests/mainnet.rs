//! Real mainnet state: all 45 380-byte accounts of the v1 program
//! (`fixtures/README.md`: fetched read-only 2026-12-06, slot 478309594),
//! and BTC/USDT's two vaults (`serum_demo/fixtures`). One snapshot each —
//! no trace, no open-orders accounts.
//!
//! Each candidate verdict is cross-checked against exact `u64` arithmetic
//! on the same bytes: Tiny Fails exactly the markets whose exact value
//! breaks the rule, and never one that keeps it.

mod common;

use common::*;
use serum_demo::{market_schema, observe_market, SERUM_DEX_V1};
use serum_numeric::arith::{word, F64_EXACT};
use serum_numeric::camera::{market, vault_schema};
use serum_numeric::ghosts::{snapshot_ns, snapshot_step};
use serum_numeric::rules::{
    snapshot_floor_model_rules, snapshot_pc_lot_rules, snapshot_rules, snapshot_vault_rules,
};
use solana_address::Address;
use solana_observe::{observe_account, AccountEnvelope};
use tiny_ir::{joined, ValueCtx};

const MARKETS: &[u8] = include_bytes!("../fixtures/v1_markets.bin");
const BTC_USDT: &str = "8AcVjMG2LTbpkjNoyq8RwysokqZunkjy3d5JDzxC6BJa";
const BTC_USDT_COIN_VAULT: &[u8] =
    include_bytes!("../../serum_demo/fixtures/btc_usdt_coin_vault.bin");
const BTC_USDT_PC_VAULT: &[u8] = include_bytes!("../../serum_demo/fixtures/btc_usdt_pc_vault.bin");

struct Rec<'a> {
    key: [u8; 32],
    address: String,
    data: &'a [u8],
}

fn markets() -> Vec<Rec<'static>> {
    MARKETS
        .chunks(412)
        .map(|r| {
            let key: [u8; 32] = r[..32].try_into().expect("32");
            Rec {
                key,
                address: Address::new_from_array(key).to_string(),
                data: &r[32..],
            }
        })
        .collect()
}

fn initialized(r: &Rec) -> bool {
    word(r.data, 5) == Some(3)
}

/// The numeric market photo under `market`, then the snapshot ghosts.
fn photo(r: &Rec) -> ValueCtx {
    let (s, c) = serum_numeric::camera::numeric_market_schema();
    let ctx = joined([("market", observe_account(&s, &c, r.data))]).expect("one name");
    snapshot_step(r.data, ctx)
}

#[test]
fn the_fixture_is_what_the_readme_says() {
    assert_eq!(MARKETS.len(), 45 * 412);
    let all = markets();
    let live: Vec<_> = all.iter().filter(|r| initialized(r)).collect();
    assert_eq!(live.len(), 42);
    for r in &live {
        assert_eq!(r.data[13..45], r.key, "{} names itself", r.address);
    }
    for r in all.iter().filter(|r| !initialized(r)) {
        assert!(r.data.iter().all(|&b| b == 0), "{} is zeroed", r.address);
    }
    assert!(all.iter().any(|r| r.address == BTC_USDT));
}

/// `serum_demo`'s structural market law on every account: the 42 markets
/// Pass with nothing open; the 3 zeroed accounts Fail (no padding frame,
/// no flags, lot sizes 0).
#[test]
fn serum_demo_market_schema_on_every_account() {
    for r in markets() {
        let env = AccountEnvelope {
            owner: Address::from_str_const(SERUM_DEX_V1).to_bytes(),
            lamports: 3_535_680,
            executable: false,
            rent_epoch: None,
            data: r.data.to_vec(),
        };
        let v = judge(
            &r.address,
            &market_schema().0,
            &observe_market(&env, &r.address),
        );
        match initialized(&r) {
            true => assert_eq!(v, PASS, "{}", r.address),
            false => assert!(v.fails.contains(&"coin_lot_size".to_string())),
        }
    }
}

/// Region 1 on real data: every initialized market's coin deposits are a
/// whole number of coin lots (the instruction speaks lots). For the three
/// zeroed accounts (lot 0) the ghost cannot take a remainder and writes
/// nothing: Undecidable — not Fail.
#[test]
fn coin_deposits_are_coin_lot_aligned_on_every_real_market() {
    let rem = snapshot_ns().key("coin_deposits_rem");
    let (mut pass, mut open_) = (0, 0);
    for r in markets() {
        let v = judge(&r.address, &snapshot_rules(), &photo(&r));
        if initialized(&r) {
            assert_eq!(v, PASS, "{}", r.address);
            pass += 1;
        } else {
            assert_eq!(v, open(&[&rem]), "{}", r.address);
            open_ += 1;
        }
    }
    assert_eq!((pass, open_), (42, 3));
}

/// Candidate "pc deposits are pc-lot aligned", on real markets: Tiny Fails
/// it on exactly the markets whose exact remainder is not 0 — most of them,
/// because a bid deposits its taker fee in native units. The ghost's
/// remainder is exact even over 2^53.
#[test]
fn pc_lot_candidate_fails_on_real_markets_exactly_where_it_is_false() {
    let (mut failed, mut over_2_53) = (0, 0);
    for r in markets().iter().filter(|r| initialized(r)) {
        let total = word(r.data, market::PC_DEPOSITS_TOTAL).unwrap();
        let lot = word(r.data, market::PC_LOT_SIZE).unwrap();
        let big = u128::from(total) > F64_EXACT;
        over_2_53 += usize::from(big);
        let p = photo(r);
        // The camera's number is Unknown exactly when it is over 2^53.
        assert_eq!(
            match p.read("market") {
                tiny_ir::Slot::Present(tiny_ir::Partial::Object(m)) => m.fields.get("pc_deposits_total"),
                _ => None,
            } == Some(&tiny_ir::Slot::unknown()),
            big,
            "{}",
            r.address
        );
        let v = judge(&r.address, &snapshot_pc_lot_rules(), &p);
        match total % lot {
            0 => assert_eq!(v, PASS, "{}", r.address),
            _ => {
                assert_eq!(v, fail(&[&snapshot_ns().key("pc_deposits_rem")]));
                failed += 1;
            }
        }
    }
    eprintln!("pc-lot candidate: {failed} of 42 real markets Fail; {over_2_53} over 2^53");
    assert!(failed > 21, "most real markets break it");
    assert_eq!(over_2_53, 4);
}

/// Candidate from the textbook floor model: `fee_rate_bps = 0` ⇒ no fee
/// ever accrued. Every real market has `fee_rate_bps` 0 or 1; several with
/// 0 have accrued fees. Tiny Fails exactly those: the v1 fee does not read
/// `fee_rate_bps` (the real-execution test shows the same, step by step).
#[test]
fn floor_model_candidate_fails_on_real_markets_that_accrued_fees() {
    let mut failed = vec![];
    for r in markets().iter().filter(|r| initialized(r)) {
        let bps = word(r.data, market::FEE_RATE_BPS).unwrap();
        let fees = word(r.data, market::PC_FEES_ACCRUED).unwrap();
        assert!(bps <= 1, "{}: {bps}", r.address);
        let v = judge(&r.address, &snapshot_floor_model_rules(), &photo(r));
        if bps == 0 && fees > 0 {
            assert_eq!(v, fail(&["market.pc_fees_accrued_dec"]), "{}", r.address);
            failed.push((r.address.clone(), fees));
        } else {
            assert_eq!(v, PASS, "{}", r.address);
        }
    }
    eprintln!("floor-model candidate fails on {failed:?}");
    assert!(!failed.is_empty());
}

/// BTC/USDT with its two real vaults. "A vault holds no more than its side
/// was credited": coin 8 100 ≤ 3 047 082 348 600 — Pass. pc: credited is
/// 37 407 500 203 133 827, over 2^53, so the ghost writes Unknown and the
/// rule is Undecidable. Equality would need the withdrawals, which no
/// snapshot holds — it is not stated here.
#[test]
fn btc_usdt_vaults_within_credited_coin_decided_pc_open() {
    let rec = markets()
        .into_iter()
        .find(|r| r.address == BTC_USDT)
        .unwrap();
    let (v, vc) = vault_schema();
    let (s, c) = serum_numeric::camera::numeric_market_schema();
    let ctx = joined([
        ("market", observe_account(&s, &c, rec.data)),
        ("coin_vault", observe_account(&v, &vc, BTC_USDT_COIN_VAULT)),
        ("pc_vault", observe_account(&v, &vc, BTC_USDT_PC_VAULT)),
    ])
    .expect("names");
    let ctx = snapshot_step(rec.data, ctx);
    assert_eq!(
        judge("btc/usdt", &snapshot_vault_rules(), &ctx),
        open(&["pc_vault.amount"])
    );
}
