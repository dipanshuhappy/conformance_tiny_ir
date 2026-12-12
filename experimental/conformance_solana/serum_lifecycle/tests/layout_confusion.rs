//! Seam (a): layout confusion. Real mainnet bytes (`fixtures/README.md`)
//! and the real 2020 ELF, judged by three readings of one account.
//!
//! V2 only **appends** a word (`referrer_rebates_accrued`, 373..381) and
//! moves the tail. So no prefix field ever shifts: the feared off-by-8
//! (`pc_fees_accrued` read from `coin_vault` bytes) does not exist here. The
//! confusion is confined to bytes 373..388, and Tiny's frame law (tail) and
//! owner law are what catch it.

use serum_demo::SERUM_DEX_V1;
use serum_lifecycle::world::World;
use serum_lifecycle::{
    fixture, known, mainnet_markets, naive, observe, protocol_schema, v1_schema, v1_slop_schema,
    v2_schema, zero_extend, SERUM_DEX_V2, V1_STRUCT_END,
};
use solana_observe::AccountEnvelope;
use tiny_ir::{eval_schema, CheckReport, FindingKind, ValueCtx};

const BTC_USDT_V1: &str = "8AcVjMG2LTbpkjNoyq8RwysokqZunkjy3d5JDzxC6BJa";
const UBXT_WUSDC_V2: &str = "7K6MPog6LskZmyaYwqtLvRUuedoiE68nirbQ9tK3LasE";
const BTC_WUSDC_V2: &str = "5LgJphS6D5zXwUVPU7eCryDBkyta3AidrJ5vjNU6BcGW";
/// 388 bytes, owned by the **V1** program, not in the serum-ts listing.
const CTXJUU: &str = "CTXjuuqLXdddQyzBr1NwBbt3yJMeyn2FxMEZbvSfVohe";

fn fails(label: &str, report: &CheckReport) -> Vec<String> {
    for f in report.fails() {
        eprintln!("[{label}] FAIL {}: {}", f.field, f.message);
    }
    let mut v: Vec<String> = report.fails().map(|f| f.field.clone()).collect();
    v.dedup();
    v
}

fn undecided(report: &CheckReport) -> Vec<&str> {
    report
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::Undecidable)
        .map(|f| f.field.as_str())
        .collect()
}

/// Every pubkey the fetch asked for came back, and each market names itself.
#[test]
fn fixtures_are_what_the_tsv_says() {
    let all = mainnet_markets();
    assert_eq!(all.len(), 54);
    for f in &all {
        assert_eq!(&f.data[..5], b"serum", "{}", f.pubkey);
        assert_eq!(&f.data[f.data.len() - 7..], b"padding", "{}", f.pubkey);
        assert_eq!(
            bs58::encode(&f.data[13..45]).into_string(),
            f.pubkey,
            "own_address"
        );
        assert_eq!(f.owner, f.listed_program, "{}", f.pubkey);
    }
    let by = |o: &str, n: usize| {
        all.iter()
            .filter(|f| f.owner == o && f.data.len() == n)
            .count()
    };
    assert_eq!(by(SERUM_DEX_V1, 380), 30);
    assert_eq!(by(SERUM_DEX_V1, 388), 1, "CTXjuu…");
    assert_eq!(by(SERUM_DEX_V2, 388), 21);
    assert_eq!(by(serum_lifecycle::SERUM_DEX_V1_BJ3J, 380), 2);
}

/// Golden: each of the 54 accounts passes the schema its **owner** (and, for
/// the V1 program, its length) selects. 0 fails, 0 undecided.
#[test]
fn every_market_passes_the_schema_its_owner_selects() {
    for f in mainnet_markets() {
        let schema = protocol_schema(&f.owner, f.data.len()).expect("a schema");
        let report = eval_schema(&schema.0, &f.photo(&schema), None);
        assert!(
            report.ok(),
            "{} {}: {}",
            f.name,
            f.pubkey,
            report.fail_summary()
        );
        assert_eq!(undecided(&report), Vec::<&str>::new(), "{}", f.pubkey);
    }
}

/// A V1 reader on a real V2 market. Tiny: the frame and the owner fail —
/// the tail slot holds the first 7 bytes of the rebates word, not "padding".
/// The naive V1 reader (no frame, no owner) **passes**, and its photo has no
/// rebates at all: UBXT/WUSDC owes referrers 109971 native pc units that a
/// V1-layout consumer never sees.
#[test]
fn v1_reader_on_a_real_v2_market_drops_owed_rebates() {
    for (pubkey, owed) in [(UBXT_WUSDC_V2, "109971"), (BTC_WUSDC_V2, "3300")] {
        let f = fixture(pubkey);
        let v1 = v1_schema(&[SERUM_DEX_V1]);
        let photo = f.photo(&v1);
        assert_eq!(
            fails("v1-on-v2", &eval_schema(&v1.0, &photo, None)),
            ["owner_program", "tail"]
        );

        let naive_report = eval_schema(&naive(&v1.0), &photo, None);
        assert!(naive_report.ok(), "{}", naive_report.fail_summary());
        assert_eq!(
            known(&photo, "referrer_rebates_accrued"),
            None,
            "the V1 photo has no such word"
        );

        let v2 = v2_schema();
        let truth = f.photo(&v2);
        assert!(eval_schema(&v2.0, &truth, None).ok());
        assert_eq!(known(&truth, "referrer_rebates_accrued"), Some(owed));
        // Every shared slot reads the same under both: nothing shifted.
        for slot in [
            "pc_fees_accrued",
            "coin_vault",
            "pc_vault",
            "fee_rate_bps",
            "asks",
        ] {
            assert_eq!(photo.values.get(slot), truth.values.get(slot), "{slot}");
        }
    }
}

/// A V2 reader on a real V1 market, bounds-checked: the rebates word and the
/// tail are past the end — Absent — and fail, with the owner law.
#[test]
fn v2_reader_on_a_real_v1_market_fails_absent_tail() {
    let f = fixture(BTC_USDT_V1);
    let v2 = v2_schema();
    let report = eval_schema(&v2.0, &f.photo(&v2), None);
    assert_eq!(
        fails("v2-on-v1", &report),
        ["owner_program", "referrer_rebates_accrued", "tail"]
    );
}

/// A V2 reader that zero-extends a short buffer. Its naive photo passes and
/// says BTC/USDT owes 29 113 321 536 119 152 native pc units of referrer
/// rebates: that is `b"padding\0"` read as a u64. Tiny on the same
/// zero-extended bytes still fails — the owner, and a tail of zeros.
#[test]
fn naive_v2_reader_reads_padding_as_rebates() {
    let f = fixture(BTC_USDT_V1);
    let v2 = v2_schema();
    let env = AccountEnvelope {
        data: zero_extend(&f.data, 388),
        ..f.envelope()
    };
    let photo = observe(&v2.0, &v2.1, &env, &f.pubkey);
    let believed = known(&photo, "referrer_rebates_accrued");
    assert_eq!(believed, Some("29113321536119152"));
    assert_eq!(
        u64::from_le_bytes(*b"padding\0").to_string(),
        believed.unwrap()
    );
    eprintln!("naive V2 consumer believes BTC/USDT referrer_rebates_accrued = {believed:?}");
    let naive_report = eval_schema(&naive(&v2.0), &photo, None);
    assert!(naive_report.ok(), "{}", naive_report.fail_summary());
    assert_eq!(
        fails("v2-zero-extended", &eval_schema(&v2.0, &photo, None)),
        ["owner_program", "tail"]
    );
}

/// HEADLINE. CTXjuu… is 388 bytes — the V2 size — and owned by the V1
/// program. The two readings a consumer can pick both go red in Tiny, each
/// for its named reason; only the program's own reading is green.
///
/// - size-keyed (V2): every slot passes **except `owner_program`**; the photo
///   says `referrer_rebates_accrued = 0`, a word the V1 program does not have
///   (the ELF tests below: it never reads or writes those bytes);
/// - owner-keyed at 380 (serum-ts V1): `tail` fails — bytes 373..380 are
///   zeros, the live, traded market breaks the 380-byte law;
/// - `v1_slop_schema(388)` (what the ELF does): 0 fails, 0 undecided.
#[test]
fn ctxjuu_size_says_v2_owner_says_v1() {
    let f = fixture(CTXJUU);
    assert_eq!((f.owner.as_str(), f.data.len()), (SERUM_DEX_V1, 388));

    let v2 = v2_schema();
    let as_v2 = f.photo(&v2);
    assert_eq!(
        fails("ctxjuu as v2", &eval_schema(&v2.0, &as_v2, None)),
        ["owner_program"]
    );
    assert_eq!(known(&as_v2, "referrer_rebates_accrued"), Some("0"));
    assert!(
        eval_schema(&naive(&v2.0), &as_v2, None).ok(),
        "a naive V2 consumer trusts it"
    );

    let v1 = v1_schema(&[SERUM_DEX_V1]);
    let as_v1 = f.photo(&v1);
    assert_eq!(
        fails("ctxjuu as v1-380", &eval_schema(&v1.0, &as_v1, None)),
        ["tail"]
    );
    assert_eq!(known(&as_v1, "tail"), Some("00000000000000"));

    let slop = v1_slop_schema(388);
    let truth = f.photo(&slop);
    let report = eval_schema(&slop.0, &truth, None);
    assert!(report.ok(), "{}", report.fail_summary());
    assert_eq!(undecided(&report), Vec::<&str>::new());
    assert_eq!(known(&truth, "slop"), Some("0000000000000000"));
    // It has traded: fees accrued on the pc side.
    assert_eq!(known(&truth, "pc_fees_accrued"), Some("1535922"));
}

/// The listing's names are not identities: the same pair name stands for a
/// V1 and a V2 market at different addresses.
#[test]
fn a_listing_name_is_not_a_market_identity() {
    let all = mainnet_markets();
    let named = |n: &str| {
        all.iter()
            .filter(|f| f.name == n)
            .map(|f| f.owner.clone())
            .collect::<Vec<_>>()
    };
    for name in ["BTC/WUSDC", "UBXT/WUSDC", "ETH/WUSDC"] {
        let owners = named(name);
        assert_eq!(owners.len(), 2, "{name}");
        assert!(
            owners.contains(&SERUM_DEX_V1.to_string())
                && owners.contains(&SERUM_DEX_V2.to_string())
        );
    }
}

// ------------------------------------------------------------ the real ELF

fn photo_of(world: &World, schema: &(tiny_ir::Schema, solana_observe::Codecs)) -> ValueCtx {
    let account = world.svm.get_account(&world.market).expect("market");
    let env = AccountEnvelope {
        owner: account.owner.to_bytes(),
        lamports: account.lamports,
        executable: account.executable,
        rent_epoch: Some(account.rent_epoch),
        data: account.data,
    };
    observe(&schema.0, &schema.1, &env, &world.market.to_string())
}

/// The ELF initializes a 388-byte account as a V1 market: the struct at
/// 5..373, 8 zero bytes it leaves alone, the tail at 381. Region-1 on the
/// frame; the length is not checked against any version (380, 388 and 396
/// all initialize).
#[test]
fn elf_initializes_a_388_byte_account_as_v1_with_slop() {
    for len in [380usize, 388, 396] {
        let mut world = World::new(len);
        world.init().expect("InitializeMarket accepts this length");
        let slop = v1_slop_schema(len);
        let report = eval_schema(&slop.0, &photo_of(&world, &slop), None);
        assert!(report.ok(), "{len}: {}", report.fail_summary());
        assert_eq!(undecided(&report), Vec::<&str>::new());
    }
    let mut world = World::new(388);
    world.init().expect("init");
    let v2 = v2_schema();
    let as_v2 = photo_of(&world, &v2);
    assert_eq!(
        fails("elf 388 as v2", &eval_schema(&v2.0, &as_v2, None)),
        ["owner_program"]
    );
    assert_eq!(known(&as_v2, "referrer_rebates_accrued"), Some("0"));
}

/// Below 380 the ELF panics mid-init (`ProgramFailedToComplete`): refused.
#[test]
fn elf_refuses_a_market_shorter_than_v1() {
    let mut world = World::new(372);
    let (err, _) = world.init().expect_err("too short");
    assert_eq!(
        err,
        solana_transaction_error::TransactionError::InstructionError(
            0,
            solana_instruction::error::InstructionError::ProgramFailedToComplete
        )
    );
}

/// Region-3 (blind): the program never reads the slop. Plant bytes there
/// (seated by hand — no instruction writes them; a real account's slop is
/// the zeros its allocation left), and MatchOrders and NewOrder still run;
/// the slop is what was planted. A V2 reader takes the planted bytes as a
/// rebates balance of 651 061 555 542 690 057.
#[test]
fn elf_never_reads_or_writes_the_slop() {
    let mut world = World::new(388);
    world.init().expect("init");
    let market = world.market;
    world.plant(&market, V1_STRUCT_END, &[9; 8]);
    world
        .match_orders(5)
        .expect("MatchOrders runs over planted slop");
    let trader = world.trader();
    let accounts = world.new_order_accounts(&trader);
    serum_lifecycle::world::send(
        &mut world.svm,
        serum_lifecycle::world::new_order_bid(1),
        accounts,
        &[&trader.owner],
    )
    .expect("NewOrder runs over planted slop");
    let data = world.data(&market);
    assert_eq!(
        &data[V1_STRUCT_END..V1_STRUCT_END + 8],
        &[9; 8],
        "the program left it"
    );

    let slop = v1_slop_schema(388);
    assert!(eval_schema(&slop.0, &photo_of(&world, &slop), None).ok());
    let v2 = v2_schema();
    let as_v2 = photo_of(&world, &v2);
    assert_eq!(
        known(&as_v2, "referrer_rebates_accrued"),
        Some("651061555542690057")
    );
    assert!(
        eval_schema(&naive(&v2.0), &as_v2, None).ok(),
        "the naive V2 photo is green"
    );
}
