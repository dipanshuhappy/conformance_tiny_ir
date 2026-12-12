//! Dogfood: SPL Token `Account` (165 bytes, no discriminator), `spl::spl_token_account_schema`.

use conformance_lang::{
    eval_rewrite, eval_rewrites, eval_schema, AbsVal, FindingKind, ValueCtx,
};
use solana_observe::spl::{spl_token_account_schema, ACCOUNT_LEN as LEN, TOKEN_PROGRAM_ID};
use solana_observe::{byte_range, observe_account, observe_envelope, AccountEnvelope, Codec};

fn token_program() -> [u8; 32] {
    bs58::decode(TOKEN_PROGRAM_ID)
        .into_vec()
        .unwrap()
        .try_into()
        .unwrap()
}

fn envelope(owner: [u8; 32], data: Vec<u8>) -> AccountEnvelope {
    AccountEnvelope {
        owner,
        lamports: 2_039_280,
        executable: false,
        rent_epoch: None,
        data,
    }
}

/// mint = 0x01.., owner = 0x02.., amount, all COptions None, delegated_amount 0.
fn account_bytes(amount: u64, state: u8) -> Vec<u8> {
    let mut b = vec![0u8; LEN];
    b[0..32].fill(0x01);
    b[32..64].fill(0x02);
    b[64..72].copy_from_slice(&amount.to_le_bytes());
    b[108] = state;
    b
}

fn amount_write(post: &[u8]) -> conformance_lang::Fact {
    let (schema, _) = spl_token_account_schema();
    let field = schema.fields.iter().find(|f| f.name == "amount").unwrap();
    Codec::U64Le.decode(&post[byte_range(field).unwrap()])
}

#[test]
fn initialized_account_passes() {
    let (schema, codecs) = spl_token_account_schema();
    let ctx = observe_envelope(
        &schema,
        &codecs,
        &envelope(token_program(), account_bytes(100, 1)),
    );
    assert_eq!(ctx.values["owner_program"], AbsVal::known(TOKEN_PROGRAM_ID));
    assert_eq!(ctx.values["lamports"], AbsVal::known("2039280"));
    assert_eq!(ctx.values["executable"], AbsVal::known("false"));
    assert_eq!(ctx.values["data_len"], AbsVal::known("165"));
    assert!(!ctx.values.contains_key("rent_epoch"), "unreported = unobserved");
    assert_eq!(ctx.values["amount"], AbsVal::known("100"));
    assert_eq!(ctx.values["delegate"], AbsVal::Absent);
    assert_eq!(ctx.values["state"], AbsVal::known("1"));
    assert_eq!(
        ctx.values["mint"],
        AbsVal::known(bs58::encode([0x01u8; 32]).into_string())
    );
    let report = eval_schema(&schema, &ctx, Some("fingers"));
    assert!(report.ok(), "{}", report.fail_summary());
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

#[test]
fn uninitialized_state_fails_on_state() {
    let (schema, codecs) = spl_token_account_schema();
    let ctx = observe_account(&schema, &codecs, &account_bytes(100, 0));
    let report = eval_schema(&schema, &ctx, Some("fingers"));
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "state");
    assert!(fails[0].message.contains("oneOf"), "{}", fails[0].message);
}

/// 100 bytes: mint, owner, amount fit; `delegate` (72..108) and everything after
/// are past the end → Absent with no geometry. `state` Absent vs `one_of` is
/// Known-illegal (we saw the slot missing) → Fail. Geometry of the missing slots
/// is Undecidable (no observed pos/len), not Fail.
#[test]
fn short_buffer_slots_are_absent() {
    let (schema, codecs) = spl_token_account_schema();
    let ctx = observe_account(&schema, &codecs, &account_bytes(100, 1)[..100]);
    assert_eq!(ctx.values["amount"], AbsVal::known("100"));
    for name in ["delegate", "state", "is_native", "delegated_amount", "close_authority"] {
        assert_eq!(ctx.values[name], AbsVal::Absent, "{name}");
        assert!(!ctx.wire.contains_key(name), "{name}");
    }
    let report = eval_schema(&schema, &ctx, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "state");
    assert!(fails[0].message.contains("absent"), "{}", fails[0].message);
    assert!(!report.fails().any(|f| f.field == "mint" || f.field == "owner"));
    assert!(report
        .findings
        .iter()
        .any(|f| f.kind == FindingKind::Undecidable && f.field == "delegate"));
}

#[test]
fn rewrite_amount_on_initialized_passes() {
    let (schema, codecs) = spl_token_account_schema();
    let pre = observe_account(&schema, &codecs, &account_bytes(100, 1));
    let write = amount_write(&account_bytes(70, 1));
    let report = eval_rewrites(&schema, &pre, "amount", &write, Some("transfer"));
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

#[test]
fn rewrite_amount_on_frozen_fails() {
    let (schema, codecs) = spl_token_account_schema();
    let pre = observe_account(&schema, &codecs, &account_bytes(100, 2));
    let write = amount_write(&account_bytes(70, 2));
    let report = eval_rewrite(&schema, &schema.rewrites[0], &pre, &write, Some("transfer"));
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{:?}", report.findings);
    assert_eq!(fails[0].field, "amount");
}

#[test]
fn rewrite_with_unobserved_state_is_undecidable() {
    let (schema, _) = spl_token_account_schema();
    let pre = ValueCtx::default().lit("amount", "100");
    let write = amount_write(&account_bytes(70, 2));
    let report = eval_rewrite(&schema, &schema.rewrites[0], &pre, &write, None);
    assert!(report.ok(), "{}", report.fail_summary());
    assert_eq!(report.findings.len(), 1);
    assert_eq!(report.findings[0].kind, FindingKind::Undecidable);
    assert_eq!(report.findings[0].field, "amount");
}

/// Fake-token-account bug class: the same 165 bytes, owned by an attacker
/// program instead of SPL Token. Every wire field reads fine; only
/// `owner_program` says this is not a token account.
#[test]
fn fake_token_account_fails_on_owner_program() {
    let (schema, codecs) = spl_token_account_schema();
    let attacker = [0x66u8; 32];
    let ctx = observe_envelope(&schema, &codecs, &envelope(attacker, account_bytes(100, 1)));
    let report = eval_schema(&schema, &ctx, Some("fingers"));
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "owner_program");
    assert!(fails[0].message.contains("oneOf"), "{}", fails[0].message);
    assert!(
        fails[0].message.contains(&bs58::encode(attacker).into_string()),
        "{}",
        fails[0].message
    );
}

/// 170 bytes under SPL Token: every slot still reads, `data_len` Fails.
#[test]
fn wrong_data_len_fails_on_data_len() {
    let (schema, codecs) = spl_token_account_schema();
    let mut data = account_bytes(100, 1);
    data.extend([0u8; 5]);
    let ctx = observe_envelope(&schema, &codecs, &envelope(token_program(), data));
    let report = eval_schema(&schema, &ctx, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "data_len");
}

/// Data-only photo (no envelope): `owner_program` / `data_len` unobserved →
/// Undecidable, never Fail.
#[test]
fn data_only_photo_leaves_envelope_undecidable() {
    let (schema, codecs) = spl_token_account_schema();
    let ctx = observe_account(&schema, &codecs, &account_bytes(100, 1));
    let report = eval_schema(&schema, &ctx, None);
    assert!(report.ok(), "{}", report.fail_summary());
    for name in ["owner_program", "data_len"] {
        assert!(report
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::Undecidable && f.field == name));
    }
}

#[test]
fn rent_epoch_observed_when_reported() {
    let (schema, codecs) = spl_token_account_schema();
    let mut env = envelope(token_program(), account_bytes(100, 1));
    env.rent_epoch = Some(361);
    let ctx = observe_envelope(&schema, &codecs, &env);
    assert_eq!(ctx.values["rent_epoch"], AbsVal::known("361"));
}

/// A `COption` tag outside {0, 1} is Known-illegal — not a decode shrug.
/// The tag is not a message field (seating it would overlap the COption
/// span), so the camera writes it as a **ghost fact** under the fixed
/// camera's namespace, and the generated rule holds it to {0, 1}.
#[test]
fn a_coption_tag_outside_zero_one_is_known_illegal() {
    let (schema, codecs) = spl_token_account_schema();
    let mut data = account_bytes(100, 1);
    // delegate tag at offset 72..76: 2 is no COption at all
    data[72..76].copy_from_slice(&2u32.to_le_bytes());
    let ctx = observe_account(&schema, &codecs, &data);
    let report = eval_schema(&schema, &ctx, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    let ghost = solana_observe::coption_tag_ns().key("delegate");
    assert_eq!(fails[0].field, ghost);
    // and the honest cases: tags 0 and 1 pass the tag rule
    for (tag, payload) in [(0u32, 0u8), (1, 3)] {
        let mut data = account_bytes(100, 1);
        data[72..76].copy_from_slice(&tag.to_le_bytes());
        data[76..108].fill(payload);
        let ctx = observe_account(&schema, &codecs, &data);
        let report = eval_schema(&schema, &ctx, None);
        assert!(report.fails().next().is_none(), "tag {tag}: {}", report.fail_summary());
    }
}
