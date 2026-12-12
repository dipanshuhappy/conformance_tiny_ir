//! Real deprecated-Serum mainnet state, judged offline from fixtures
//! (`fixtures/README.md`: pubkeys, fetch date, slots, hashes).
//!
//! Golden first: the real market and its real vaults satisfy every law.
//! Then planted bugs, one per law, each failing for its **named** reason.

use conformance_lang::{eval_schema, AbsVal, CheckReport, FindingKind, ValueCtx};
use serum_demo::{
    create_program_address, market_and_vaults, market_schema, market_vaults_schema, observe_market,
    offset, vault_signer_ns, SERUM_DEX_V1,
};
use solana_observe::spl::spl_token_account_schema;
use solana_observe::{observe_envelope, AccountEnvelope};

const MARKET: &[u8] = include_bytes!("../fixtures/btc_usdt_market.bin");
const COIN_VAULT: &[u8] = include_bytes!("../fixtures/btc_usdt_coin_vault.bin");
const PC_VAULT: &[u8] = include_bytes!("../fixtures/btc_usdt_pc_vault.bin");

/// BTC/USDT (deprecated), fetched 2026-12-06, slot 478244916.
const MARKET_ADDRESS: &str = "8AcVjMG2LTbpkjNoyq8RwysokqZunkjy3d5JDzxC6BJa";
/// `MarketState.coin_vault` (bytes 117..149), fetched 2026-12-06, slot 478244671.
const COIN_VAULT_ADDRESS: &str = "5piQPUuxpGR1HVDA7vMJneH3bcogmXJo7crgNmwaP49D";
/// `MarketState.pc_vault` (bytes 165..197), fetched 2026-12-06, slot 478244672.
const PC_VAULT_ADDRESS: &str = "5Gb6ngdANPa3upkaGbcR9ib55PcsktDhiQcsVr3XCZhj";
/// Both vaults' SPL `owner` on mainnet.
const VAULT_SIGNER: &str = "4rJea7ape61LD6CredX9Xd5mWpKQiJrcWwencsUe1s5r";

const TOKEN_PROGRAM: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";

fn key(b58: &str) -> [u8; 32] {
    bs58::decode(b58)
        .into_vec()
        .expect("base58")
        .try_into()
        .expect("32 bytes")
}

/// The market envelope as mainnet reported it.
fn market_photo(data: &[u8]) -> ValueCtx {
    let env = AccountEnvelope {
        owner: key(SERUM_DEX_V1),
        lamports: 3_535_680,
        executable: false,
        rent_epoch: Some(u64::MAX),
        data: data.to_vec(),
    };
    observe_market(&env, MARKET_ADDRESS)
}

/// A vault envelope as mainnet reported it.
fn vault_photo(data: &[u8]) -> ValueCtx {
    let (schema, codecs) = spl_token_account_schema();
    let env = AccountEnvelope {
        owner: key(TOKEN_PROGRAM),
        lamports: 2_039_280,
        executable: false,
        rent_epoch: Some(u64::MAX),
        data: data.to_vec(),
    };
    observe_envelope(&schema, &codecs, &env)
}

fn judge_market(data: &[u8]) -> CheckReport {
    eval_schema(&market_schema().0, &market_photo(data), None)
}

fn judge_vault(data: &[u8]) -> CheckReport {
    eval_schema(&spl_token_account_schema().0, &vault_photo(data), None)
}

fn joined_photo(market: &[u8], coin: &[u8], pc: &[u8]) -> ValueCtx {
    market_and_vaults(market_photo(market), vault_photo(coin), vault_photo(pc))
        .expect("three parts, three names")
}

fn judge_joined(market: &[u8], coin: &[u8], pc: &[u8]) -> CheckReport {
    eval_schema(
        &market_vaults_schema(),
        &joined_photo(market, coin, pc),
        None,
    )
}

fn undecided(report: &CheckReport) -> Vec<&str> {
    report
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::Undecidable)
        .map(|f| f.field.as_str())
        .collect()
}

/// The failing fields, each failure message printed verbatim (`--nocapture`).
fn fails(label: &str, report: &CheckReport) -> Vec<String> {
    for f in report.fails() {
        eprintln!("[{label}] FAIL {}: {}", f.field, f.message);
    }
    report.fails().map(|f| f.field.clone()).collect()
}

fn planted(at: usize, bytes: &[u8]) -> Vec<u8> {
    let mut data = MARKET.to_vec();
    data[at..at + bytes.len()].copy_from_slice(bytes);
    data
}

// ---------------------------------------------------------------- golden

#[test]
fn the_fixtures_are_what_the_readme_says() {
    assert_eq!(MARKET.len(), 380);
    assert_eq!(&MARKET[..5], b"serum");
    assert_eq!(&MARKET[373..], b"padding");
    assert_eq!(COIN_VAULT.len(), 165);
    assert_eq!(PC_VAULT.len(), 165);
    let at = |o: usize| bs58::encode(&MARKET[o..o + 32]).into_string();
    assert_eq!(at(offset::OWN_ADDRESS), MARKET_ADDRESS);
    assert_eq!(at(offset::COIN_VAULT), COIN_VAULT_ADDRESS);
    assert_eq!(at(offset::PC_VAULT), PC_VAULT_ADDRESS);
}

/// The real market satisfies every law, tiling included; nothing is left
/// undecided — every slot is in the 380 bytes and every number fits 2^53.
#[test]
fn golden_market_passes_every_law() {
    let report = judge_market(MARKET);
    assert!(report.ok(), "{}", report.fail_summary());
    assert_eq!(
        undecided(&report),
        Vec::<&str>::new(),
        "{}",
        report.undecided_summary()
    );
}

/// The real vaults are honest SPL token accounts.
#[test]
fn golden_vaults_pass_spl() {
    for (name, data) in [("coin", COIN_VAULT), ("pc", PC_VAULT)] {
        let report = judge_vault(data);
        assert!(report.ok(), "{name}: {}", report.fail_summary());
        assert_eq!(
            undecided(&report),
            Vec::<&str>::new(),
            "{name}: {}",
            report.undecided_summary()
        );
    }
}

/// The showcase: one photo of market + vaults. The step derives the vault
/// signer from the market's address and nonce; it equals the key mainnet
/// shows as both vaults' owner. Mints match per side. 0 fails, 0 open.
#[test]
fn golden_market_and_vaults_agree_with_the_ghost() {
    let ctx = joined_photo(MARKET, COIN_VAULT, PC_VAULT);
    assert_eq!(
        ctx.values.get(&vault_signer_ns().key("address")),
        Some(&AbsVal::known(VAULT_SIGNER)),
        "the step derived mainnet's vault signer"
    );
    let report = eval_schema(&market_vaults_schema(), &ctx, None);
    assert!(report.ok(), "{}", report.fail_summary());
    assert_eq!(
        undecided(&report),
        Vec::<&str>::new(),
        "{}",
        report.undecided_summary()
    );
}

#[test]
fn the_ghost_is_a_ghost() {
    assert!(vault_signer_ns().key("address").starts_with('#'));
}

// ---------------------------------------------------------- planted bugs

#[test]
fn planted_head_byte_fails_padding() {
    let report = judge_market(&planted(0, b"S"));
    assert_eq!(fails("head", &report), ["head"]);
}

#[test]
fn planted_flags_5_fails_flags() {
    let report = judge_market(&planted(offset::ACCOUNT_FLAGS, &[5]));
    assert_eq!(fails("flags", &report), ["account_flags"]);
}

/// 131 = Initialized | Market | Disabled: a dead market is legal state.
#[test]
fn disabled_market_is_legal() {
    let report = judge_market(&planted(offset::ACCOUNT_FLAGS, &[131]));
    assert!(report.ok(), "{}", report.fail_summary());
}

#[test]
fn planted_own_address_fails_self_address() {
    let report = judge_market(&planted(offset::OWN_ADDRESS, &[7; 32]));
    assert_eq!(fails("own_address", &report), ["own_address"]);
}

#[test]
fn planted_fee_20000_fails_range() {
    let report = judge_market(&planted(offset::FEE_RATE_BPS, &20_000u64.to_le_bytes()));
    assert_eq!(fails("fee", &report), ["fee_rate_bps"]);
}

/// 10000 bps = 100%: the edge is legal.
#[test]
fn fee_10000_is_legal() {
    let report = judge_market(&planted(offset::FEE_RATE_BPS, &10_000u64.to_le_bytes()));
    assert!(report.ok(), "{}", report.fail_summary());
}

#[test]
fn planted_zero_lot_size_fails_range() {
    let report = judge_market(&planted(349, &0u64.to_le_bytes()));
    assert_eq!(fails("lot", &report), ["coin_lot_size"]);
}

/// The market is owned by some other program: the fake-market class.
#[test]
fn planted_foreign_owner_fails_owner_program() {
    let env = AccountEnvelope {
        owner: key(TOKEN_PROGRAM),
        lamports: 3_535_680,
        executable: false,
        rent_epoch: Some(u64::MAX),
        data: MARKET.to_vec(),
    };
    let report = eval_schema(
        &market_schema().0,
        &observe_market(&env, MARKET_ADDRESS),
        None,
    );
    assert_eq!(fails("owner", &report), ["owner_program"]);
}

/// Vault fixtures swapped: each vault holds the other side's mint. Both
/// mint rules fail; the owner rules still pass (one signer owns both).
#[test]
fn planted_swapped_vaults_fail_both_mint_rules() {
    let report = judge_joined(MARKET, PC_VAULT, COIN_VAULT);
    assert_eq!(fails("swap", &report), ["coin_vault.mint", "pc_vault.mint"]);
}

fn nonce_market(nonce: u64) -> Vec<u8> {
    planted(offset::VAULT_SIGNER_NONCE, &nonce.to_le_bytes())
}

fn derives(nonce: u64) -> Option<[u8; 32]> {
    create_program_address(
        &[&key(MARKET_ADDRESS), &nonce.to_le_bytes()],
        &key(SERUM_DEX_V1),
    )
}

/// For this market, nonces 1, 2 and 3 hash to curve points; 4 is the first
/// after mainnet's 0 that lands off the curve. It derives a key that is not
/// the vaults' owner: both owner rules fail against the ghost.
#[test]
fn planted_nonce_fails_vault_owner_ghost() {
    assert!(
        (1..=3).all(|n| derives(n).is_none()),
        "1..=3 are curve points"
    );
    let wrong = derives(4).expect("nonce 4 lands off the curve");
    assert_eq!(
        bs58::encode(wrong).into_string(),
        "22GdnCLZUxnfMuZqVLsAXXNfniF8JomCvhvYdcUuSoca"
    );
    let report = judge_joined(&nonce_market(4), COIN_VAULT, PC_VAULT);
    assert_eq!(
        fails("nonce", &report),
        ["coin_vault.owner", "pc_vault.owner"]
    );
}

/// A nonce whose hash is a curve point has no program address: the step
/// writes nothing and both owner rules stay open — never a guess.
#[test]
fn on_curve_nonce_leaves_owner_rules_open() {
    assert!(derives(1).is_none(), "nonce 1 is a curve point");
    let ctx = joined_photo(&nonce_market(1), COIN_VAULT, PC_VAULT);
    assert!(!ctx.values.contains_key(&vault_signer_ns().key("address")));
    let report = eval_schema(&market_vaults_schema(), &ctx, None);
    assert!(report.ok(), "{}", report.fail_summary());
    assert_eq!(undecided(&report), ["coin_vault.owner", "pc_vault.owner"]);
}

/// Cut off before the tail: the camera looked, and the tail is not there.
#[test]
fn truncated_market_fails_absent_tail() {
    let report = judge_market(&MARKET[..offset::TAIL]);
    assert_eq!(fails("truncated", &report), ["tail"]);
}

/// Cut deeper: every slot past the end is Absent, and each law there fails
/// (a lot size has two laws, so it fails twice).
#[test]
fn truncated_deeper_fails_every_missing_slot() {
    let report = judge_market(&MARKET[..300]);
    let mut failed = fails("truncated-300", &report);
    failed.dedup();
    assert_eq!(
        failed,
        [
            "bids",
            "asks",
            "coin_lot_size",
            "pc_lot_size",
            "fee_rate_bps",
            "tail"
        ]
    );
}
