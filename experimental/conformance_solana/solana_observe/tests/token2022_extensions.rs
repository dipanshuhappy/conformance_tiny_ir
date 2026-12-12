//! Token-2022 `Account`: 165-byte base, `account_type` at byte 165, TLV
//! extensions from byte 166 (`u16` LE type, `u16` LE length, data).

use conformance_lang::{defined, eval_schema, AbsVal, FindingKind};
use solana_observe::spl::{
    observe_token2022, observe_token2022_account, token2022_account_schema, ACCOUNT_LEN,
};
use solana_observe::tag_field;

fn base() -> Vec<u8> {
    let mut b = vec![0u8; ACCOUNT_LEN];
    b[0..32].fill(0x01);
    b[32..64].fill(0x02);
    b[64..72].copy_from_slice(&100u64.to_le_bytes());
    b[108] = 1;
    b
}

fn tlv(ty: u16, data: &[u8]) -> Vec<u8> {
    let mut e = ty.to_le_bytes().to_vec();
    e.extend_from_slice(&(data.len() as u16).to_le_bytes());
    e.extend_from_slice(data);
    e
}

/// base + AccountType::Account + entries.
fn account(entries: &[Vec<u8>]) -> Vec<u8> {
    let mut b = base();
    b.push(2);
    for e in entries {
        b.extend_from_slice(e);
    }
    b
}

fn record(pairs: &[(&str, &str)]) -> AbsVal {
    AbsVal::Record(
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), AbsVal::known(*v)))
            .collect(),
    )
}

fn geometry(ctx: &conformance_lang::ValueCtx, name: &str) -> (usize, usize) {
    let w = &ctx.wire[name];
    (w.pos.unwrap(), w.len.unwrap())
}

#[test]
fn immutable_owner_and_memo_transfer_observed() {
    let bytes = account(&[tlv(7, &[]), tlv(8, &[1])]);
    let ctx = observe_token2022_account(&bytes);
    assert_eq!(ctx.values["amount"], AbsVal::known("100"));
    assert_eq!(ctx.values["account_type"], AbsVal::known("2"));
    assert_eq!(ctx.values["immutable_owner"], record(&[]));
    assert_eq!(
        ctx.values["memo_transfer"],
        record(&[("require_incoming_transfer_memos", "true")])
    );
    // TLV starts at byte 166 → pos 167. ImmutableOwner = 4 + 0; MemoTransfer = 4 + 1.
    assert_eq!(geometry(&ctx, "immutable_owner"), (167, 4));
    assert_eq!(geometry(&ctx, "memo_transfer"), (171, 5));
    // The walk finished and never met TransferFeeAmount: Absent.
    assert_eq!(ctx.values["transfer_fee_amount"], AbsVal::Absent);

    let (schema, _) = token2022_account_schema();
    assert_eq!(schema.width, None);
    let report = eval_schema(&schema, &ctx, None);
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

#[test]
fn transfer_fee_amount_decoded() {
    let bytes = account(&[tlv(2, &55u64.to_le_bytes())]);
    let ctx = observe_token2022_account(&bytes);
    assert_eq!(
        ctx.values["transfer_fee_amount"],
        record(&[("withheld_amount", "55")])
    );
    assert_eq!(geometry(&ctx, "transfer_fee_amount"), (167, 12));
}

/// 165 bytes, no extensions: no type byte, which is legal (Absent, not Fail).
#[test]
fn no_extensions_account_passes() {
    let ctx = observe_token2022_account(&base());
    assert_eq!(ctx.values["account_type"], AbsVal::Absent);
    assert_eq!(ctx.values["immutable_owner"], AbsVal::Absent);
    let (schema, _) = token2022_account_schema();
    let report = eval_schema(&schema, &ctx, None);
    assert!(report.ok(), "{}", report.fail_summary());
}

/// A Mint-typed (1) extension region on an Account → Fail on `account_type`.
#[test]
fn mint_account_type_fails_on_account_type() {
    let mut bytes = account(&[tlv(7, &[])]);
    bytes[165] = 1;
    let ctx = observe_token2022_account(&bytes);
    let (schema, _) = token2022_account_schema();
    let report = eval_schema(&schema, &ctx, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "account_type");
}

/// Type 99: the camera has no decoder. Unnamed by the Schema → `tlv.99`
/// Unknown (still seated, so later entries keep their positions); named by a
/// Schema `Tag("99")` field with `defined()` → Undecidable, never Fail.
#[test]
fn unknown_extension_is_unknown_not_fail() {
    let bytes = account(&[tlv(99, &[0xaa, 0xbb]), tlv(7, &[])]);
    let ctx = observe_token2022_account(&bytes);
    assert_eq!(ctx.values["tlv.99"], AbsVal::Unknown);
    assert_eq!(geometry(&ctx, "tlv.99"), (167, 6));
    assert_eq!(geometry(&ctx, "immutable_owner"), (173, 4));

    let (mut schema, codecs) = token2022_account_schema();
    schema.fields.push(tag_field("mystery", "99", vec![defined()]));
    let ctx = observe_token2022(&schema, &codecs, &bytes);
    assert_eq!(ctx.values["mystery"], AbsVal::Unknown);
    let report = eval_schema(&schema, &ctx, None);
    assert!(report.ok(), "{}", report.fail_summary());
    assert!(report
        .findings
        .iter()
        .any(|f| f.kind == FindingKind::Undecidable && f.field == "mystery"));
}

/// MemoTransfer declares 5 bytes but 1 is left: `memo_transfer` Absent (no
/// geometry); the walk stops, so `transfer_fee_amount` is unobserved — not Absent.
#[test]
fn tlv_past_end_is_absent_and_later_unobserved() {
    let mut bytes = account(&[tlv(7, &[])]);
    bytes.extend_from_slice(&8u16.to_le_bytes());
    bytes.extend_from_slice(&5u16.to_le_bytes());
    bytes.push(1);
    let ctx = observe_token2022_account(&bytes);
    assert_eq!(ctx.values["immutable_owner"], record(&[]));
    assert_eq!(ctx.values["memo_transfer"], AbsVal::Absent);
    assert!(!ctx.wire.contains_key("memo_transfer"));
    assert!(!ctx.values.contains_key("transfer_fee_amount"));
    let (schema, _) = token2022_account_schema();
    assert!(eval_schema(&schema, &ctx, None).ok());
}

/// Type 0 (Uninitialized) ends the extensions; trailing zeros are not entries.
#[test]
fn uninitialized_type_ends_walk() {
    let mut bytes = account(&[tlv(8, &[0])]);
    bytes.extend_from_slice(&[0u8; 8]);
    let ctx = observe_token2022_account(&bytes);
    assert_eq!(
        ctx.values["memo_transfer"],
        record(&[("require_incoming_transfer_memos", "false")])
    );
    assert_eq!(ctx.values["immutable_owner"], AbsVal::Absent);
    assert!(!ctx.values.keys().any(|k| k.starts_with("tlv.")));
}
