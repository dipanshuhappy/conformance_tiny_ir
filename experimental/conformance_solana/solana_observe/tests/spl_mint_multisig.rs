//! SPL Token `Mint` (82 bytes) and `Multisig` (355 bytes).

use conformance_lang::{eval_schema, AbsVal};
use solana_observe::observe_account;
use solana_observe::spl::{mint_schema, multisig_schema, MINT_LEN, MULTISIG_LEN};

/// mint_authority Some(0x05..), supply, decimals, is_initialized, freeze None.
fn mint_bytes(supply: u64, decimals: u8, is_initialized: u8) -> Vec<u8> {
    let mut b = vec![0u8; MINT_LEN];
    b[0] = 1;
    b[4..36].fill(0x05);
    b[36..44].copy_from_slice(&supply.to_le_bytes());
    b[44] = decimals;
    b[45] = is_initialized;
    b
}

#[test]
fn initialized_mint_passes() {
    let (schema, codecs) = mint_schema();
    let ctx = observe_account(&schema, &codecs, &mint_bytes(1_000_000, 6, 1));
    assert_eq!(
        ctx.values["mint_authority"],
        AbsVal::known(bs58::encode([0x05u8; 32]).into_string())
    );
    assert_eq!(ctx.values["supply"], AbsVal::known("1000000"));
    assert_eq!(ctx.values["decimals"], AbsVal::known("6"));
    assert_eq!(ctx.values["is_initialized"], AbsVal::known("true"));
    assert_eq!(ctx.values["freeze_authority"], AbsVal::Absent);
    let report = eval_schema(&schema, &ctx, None);
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

/// `decimals` is not bounded by SPL: 200 decimals is legal data.
#[test]
fn mint_decimals_unbounded() {
    let (schema, codecs) = mint_schema();
    let ctx = observe_account(&schema, &codecs, &mint_bytes(1, 200, 1));
    assert!(eval_schema(&schema, &ctx, None).findings.is_empty());
}

#[test]
fn uninitialized_mint_fails_on_is_initialized() {
    let (schema, codecs) = mint_schema();
    let ctx = observe_account(&schema, &codecs, &mint_bytes(1, 6, 0));
    let report = eval_schema(&schema, &ctx, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "is_initialized");
}

/// Bool byte 2 is unreadable: Unknown, Undecidable, not Fail.
#[test]
fn mint_bool_byte_two_is_unknown() {
    let (schema, codecs) = mint_schema();
    let ctx = observe_account(&schema, &codecs, &mint_bytes(1, 6, 2));
    assert_eq!(ctx.values["is_initialized"], AbsVal::Unknown);
    assert!(eval_schema(&schema, &ctx, None).ok());
}

fn multisig_bytes(m: u8, n: u8, is_initialized: u8) -> Vec<u8> {
    let mut b = vec![0u8; MULTISIG_LEN];
    b[0] = m;
    b[1] = n;
    b[2] = is_initialized;
    for (i, slot) in b[3..].chunks_mut(32).take(usize::from(n.min(11))).enumerate() {
        slot.fill(i as u8 + 1);
    }
    b
}

#[test]
fn two_of_three_multisig_passes() {
    let (schema, codecs) = multisig_schema();
    let ctx = observe_account(&schema, &codecs, &multisig_bytes(2, 3, 1));
    // counts are numbers: they enter an order
    assert_eq!(ctx.values["m"], AbsVal::num(2.0));
    assert_eq!(ctx.values["n"], AbsVal::num(3.0));
    let report = eval_schema(&schema, &ctx, None);
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

/// One red per multisig law: m = 0, n = 12, uninitialized.
#[test]
fn multisig_each_law_fails_on_its_field() {
    let (schema, codecs) = multisig_schema();
    for (bytes, field) in [
        (multisig_bytes(0, 3, 1), "m"),
        (multisig_bytes(2, 12, 1), "n"),
        (multisig_bytes(2, 3, 0), "is_initialized"),
    ] {
        let ctx = observe_account(&schema, &codecs, &bytes);
        let report = eval_schema(&schema, &ctx, None);
        let fails: Vec<_> = report.fails().collect();
        assert_eq!(fails.len(), 1, "{field}: {}", report.fail_summary());
        assert_eq!(fails[0].field, field);
    }
}

/// `m > n` (3-of-2): more signers required than exist. `le_field` on numbers.
#[test]
fn multisig_m_greater_than_n_fails_on_m() {
    let (schema, codecs) = multisig_schema();
    let ctx = observe_account(&schema, &codecs, &multisig_bytes(3, 2, 1));
    let report = eval_schema(&schema, &ctx, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "m");
    assert!(fails[0].message.contains("not <="), "{}", fails[0].message);
    // and 2-of-2 is fine
    let ctx = observe_account(&schema, &codecs, &multisig_bytes(2, 2, 1));
    assert!(eval_schema(&schema, &ctx, None).ok());
}
