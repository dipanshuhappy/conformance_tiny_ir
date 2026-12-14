//! One instruction, one photo: SPL Token `Transfer` (tag 3, `amount: u64`),
//! accounts `[source (w), destination (w), owner (signer)]`.

use conformance_lang::{
    eval_schema, nested, one_of, pred_eq, when, FindingKind, Partial, Schema, Slot, ValueCtx,
};
use solana_observe::spl::{spl_token_account_schema, TOKEN_PROGRAM_ID};
use solana_observe::{
    observe_envelope, observe_instruction, path_field, AccountEnvelope, AccountMeta, Codec,
    Codecs, Instruction, Layout,
};

const TRANSFER: u8 = 3;
const ACCOUNTS: [&str; 3] = ["source", "destination", "owner"];

fn token_program() -> [u8; 32] {
    bs58::decode(TOKEN_PROGRAM_ID)
        .into_vec()
        .unwrap()
        .try_into()
        .unwrap()
}

fn data_layout() -> (Vec<(String, Layout)>, Codecs) {
    let layouts = vec![
        ("discriminator".to_string(), Layout::Fixed(1)),
        ("amount".to_string(), Layout::Fixed(8)),
    ];
    let codecs = [("discriminator", Codec::U8), ("amount", Codec::U64Le)]
        .into_iter()
        .collect();
    (layouts, codecs)
}

/// `accounts.owner.is_signer ∈ {"true"}` on a Transfer: `when` gates the
/// `nested` walk on the same photo's `data.discriminator`.
fn token_instruction_schema() -> Schema {
    let signer = Schema {
        name: "Signer".into(),
        width: None,
        fields: vec![path_field("is_signer", vec![one_of(&["true"])])],
        rewrites: vec![],
        rest: None,
    };
    Schema {
        name: "spl_token::Instruction".into(),
        width: None,
        fields: vec![
            path_field("program_id", vec![one_of(&[TOKEN_PROGRAM_ID])]),
            path_field(
                "accounts.owner",
                vec![when(pred_eq("data.discriminator", "3"), nested(signer))],
            ),
        ],
        rewrites: vec![],
        rest: None,
    }
}

fn meta(byte: u8, is_signer: bool, is_writable: bool) -> AccountMeta {
    AccountMeta {
        pubkey: [byte; 32],
        is_signer,
        is_writable,
    }
}

fn transfer(owner_signs: bool, amount: u64) -> Instruction {
    let mut data = vec![TRANSFER];
    data.extend_from_slice(&amount.to_le_bytes());
    Instruction {
        program_id: token_program(),
        accounts: vec![meta(1, false, true), meta(2, false, true), meta(3, owner_signs, false)],
        data,
    }
}

fn photo(ix: &Instruction, photos: &[Option<ValueCtx>]) -> ValueCtx {
    let (layouts, codecs) = data_layout();
    observe_instruction(&codecs, &layouts, ix, &ACCOUNTS, photos)
}

#[test]
fn transfer_photo_keys() {
    let ctx = photo(&transfer(true, 70), &[]);
    assert_eq!(ctx.read("program_id"), &Slot::known(TOKEN_PROGRAM_ID));
    assert_eq!(ctx.read("data.discriminator"), &Slot::known("3"));
    assert_eq!(ctx.read("data.amount"), &Slot::known("70"));
    let w = &ctx.wire["data.amount"];
    assert_eq!((w.pos, w.len), (Some(2), Some(8)));
    let Slot::Present(Partial::Object(owner)) = ctx.read("accounts.owner") else {
        panic!("{:?}", ctx.read("accounts.owner"));
    };
    assert_eq!(owner.read("pubkey"), &Slot::known(bs58::encode([3u8; 32]).into_string()));
    assert_eq!(owner.read("is_signer"), &Slot::known("true"));
    assert_eq!(owner.read("is_writable"), &Slot::known("false"));
}

#[test]
fn signed_transfer_passes() {
    let ctx = photo(&transfer(true, 70), &[]);
    let report = eval_schema(&token_instruction_schema(), &ctx, None);
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

/// Missing-signer bug class: the owner is named but did not sign. The `when`
/// wraps `nested`, so the Fail is reported on `accounts.owner` and names the
/// inner field `is_signer`.
#[test]
fn unsigned_transfer_fails_on_owner_is_signer() {
    let ctx = photo(&transfer(false, 70), &[]);
    let report = eval_schema(&token_instruction_schema(), &ctx, Some("transfer"));
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "accounts.owner");
    assert!(fails[0].message.contains("`is_signer`"), "{}", fails[0].message);
    assert!(fails[0].message.contains("\"false\""), "{}", fails[0].message);
}

/// Not a Transfer (tag 7 = MintTo): the signer rule does not apply.
#[test]
fn signer_rule_only_on_transfer() {
    let mut ix = transfer(false, 70);
    ix.data[0] = 7;
    let report = eval_schema(&token_instruction_schema(), &photo(&ix, &[]), None);
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

/// Instruction data too short to hold the tag: `data.discriminator` Absent,
/// the `when` predicate is false (Absent ≠ "3"), nothing Fails.
#[test]
fn empty_data_discriminator_absent() {
    let mut ix = transfer(false, 70);
    ix.data.clear();
    let ctx = photo(&ix, &[]);
    assert_eq!(ctx.read("data.discriminator"), &Slot::Absent);
    assert!(!ctx.root.fields.contains_key("data.amount"));
    let report = eval_schema(&token_instruction_schema(), &ctx, None);
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

/// The instruction passes two accounts for three names: `accounts.owner` is
/// Absent; on a Transfer the nested walk Fails it.
#[test]
fn missing_owner_account_fails_on_owner() {
    let mut ix = transfer(true, 70);
    ix.accounts.truncate(2);
    let ctx = photo(&ix, &[]);
    assert_eq!(ctx.read("accounts.owner"), &Slot::Absent);
    let report = eval_schema(&token_instruction_schema(), &ctx, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "accounts.owner");
    assert!(fails[0].message.contains("absent"), "{}", fails[0].message);
}

fn token_account_photo(owner_program: [u8; 32]) -> ValueCtx {
    let (schema, codecs) = spl_token_account_schema();
    let mut data = vec![0u8; 165];
    data[0..32].fill(0x01);
    data[32..64].fill(0x03);
    data[64..72].copy_from_slice(&100u64.to_le_bytes());
    data[108] = 1;
    let env = AccountEnvelope {
        owner: owner_program,
        lamports: 2_039_280,
        executable: false,
        rent_epoch: None,
        data,
    };
    observe_envelope(&schema, &codecs, &env)
}

/// The account photo rides in the instruction photo: `nested(spl_token_account)`
/// on `accounts.source` catches a fake (attacker-owned) source account.
/// The nested walk sees values only, so declared `at` / `width` are
/// Undecidable there, never Fail.
#[test]
fn fake_source_account_fails_inside_instruction_photo() {
    let (account, _) = spl_token_account_schema();
    let schema = Schema {
        name: "spl_token::Transfer".into(),
        width: None,
        fields: vec![path_field("accounts.source", vec![nested(account)])],
        rewrites: vec![],
        rest: None,
    };

    let real = photo(&transfer(true, 70), &[Some(token_account_photo(token_program()))]);
    let Slot::Present(Partial::Object(source)) = real.read("accounts.source") else {
        panic!("{:?}", real.read("accounts.source"));
    };
    assert_eq!(source.read("amount"), &Slot::known("100"));
    assert_eq!(source.read("is_writable"), &Slot::known("true"));
    let report = eval_schema(&schema, &real, None);
    assert!(report.ok(), "{}", report.fail_summary());
    assert!(report
        .findings
        .iter()
        .all(|f| f.kind == FindingKind::Undecidable && f.message.contains("no observed")));

    let fake = photo(&transfer(true, 70), &[Some(token_account_photo([0x66; 32]))]);
    let report = eval_schema(&schema, &fake, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "accounts.source.owner_program");
}
