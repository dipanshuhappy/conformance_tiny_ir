//! B5: `instructions[]` → `InstructionSpec`, Escrow `take(amount: u64)` with
//! accounts `escrow` (writable, PDA, has_one maker), `maker`, `taker`
//! (signer, writable).
//!
//! The signer / writable rules are `when(data.discriminator == hex,
//! nested(..))` per account; `when` wrapping `nested` reports the Fail under
//! the outer key (`accounts.taker`) with the inner field in the message.

use conformance_lang::{eval_schema, CheckReport, Finding, Schema, ValueCtx};
use serde_json::{json, Value};
use solana_idl::{instruction_spec, IdlError, InstructionSpec, PdaSpec, Relation};
use solana_observe::{observe_instruction, AccountMeta, Codec, Instruction, Layout};

/// `sha256("global:take")[..8]` = `95e23468068ee627`.
const TAKE: [u8; 8] = [149, 226, 52, 104, 6, 142, 230, 39];

fn v30() -> Value {
    serde_json::from_str(include_str!("fixtures/escrow_v30.json")).unwrap()
}

fn legacy() -> Value {
    serde_json::from_str(include_str!("fixtures/escrow_legacy.json")).unwrap()
}

fn geometry(schema: &Schema, name: &str) -> Option<(usize, usize)> {
    let w = schema
        .fields
        .iter()
        .find(|f| f.name == name)?
        .wire
        .as_ref()?;
    Some((w.pos?, w.len?))
}

fn meta(byte: u8, is_signer: bool, is_writable: bool) -> AccountMeta {
    AccountMeta {
        pubkey: [byte; 32],
        is_signer,
        is_writable,
    }
}

fn take(discriminator: [u8; 8], escrow_writable: bool, taker_signs: bool) -> Instruction {
    let mut data = discriminator.to_vec();
    data.extend_from_slice(&70u64.to_le_bytes());
    Instruction {
        program_id: [9; 32],
        accounts: vec![
            meta(1, false, escrow_writable),
            meta(2, false, false),
            meta(3, taker_signs, true),
        ],
        data,
    }
}

fn photo(spec: &InstructionSpec, ix: &Instruction) -> ValueCtx {
    let names: Vec<&str> = spec.account_names.iter().map(String::as_str).collect();
    observe_instruction(&spec.data_codecs, &spec.data_layouts, ix, &names, &[])
}

fn fails(report: &CheckReport) -> Vec<&Finding> {
    report.fails().collect()
}

#[test]
fn v30_and_legacy_take_are_the_same_rules() {
    let a = instruction_spec(&v30(), "take").unwrap();
    let b = instruction_spec(&legacy(), "take").unwrap();
    assert_eq!(a.schema.width, b.schema.width);
    // Both carry the PDA seeds, so both get the PDA rule. A legacy IDL has no
    // `relations`, so v30 is strictly stronger by exactly the has_one field.
    let shared = b.schema.fields.len();
    assert_eq!(
        format!("{:?}", &a.schema.fields[..shared]),
        format!("{:?}", b.schema.fields)
    );
    assert_eq!(b.schema.fields[shared - 1].name, "accounts.escrow.pubkey");
    assert_eq!(a.schema.fields.len(), shared + 1);
    assert_eq!(a.schema.fields[shared].name, "accounts.escrow.maker");
    assert_eq!(a.data_codecs.0, b.data_codecs.0);
    assert_eq!(a.data_layouts, b.data_layouts);
    assert_eq!(a.account_names, b.account_names);
    assert_eq!(a.account_names, ["escrow", "maker", "taker"]);
}

#[test]
fn legacy_take_discriminator_is_sha256_of_global_take() {
    let listed: Vec<u8> = v30()["instructions"][0]["discriminator"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b.as_u64().unwrap() as u8)
        .collect();
    assert_eq!(listed, TAKE);
    let spec = instruction_spec(&legacy(), "take").unwrap();
    let disc = &spec.schema.fields[0];
    assert_eq!(disc.name, "data.discriminator");
    assert_eq!(
        format!("{:?}", disc.invariants),
        r#"[OneOf(["95e23468068ee627"])]"#
    );
}

#[test]
fn take_data_layout() {
    let spec = instruction_spec(&v30(), "take").unwrap();
    assert_eq!(
        spec.data_layouts,
        vec![
            ("discriminator".to_string(), Layout::Fixed(8)),
            ("amount".to_string(), Layout::Fixed(8)),
        ]
    );
    assert_eq!(spec.data_codecs.0["discriminator"], Codec::Bytes);
    assert_eq!(spec.data_codecs.0["amount"], Codec::U64Le);
    assert_eq!(geometry(&spec.schema, "data.discriminator"), Some((1, 8)));
    assert_eq!(geometry(&spec.schema, "data.amount"), Some((9, 8)));
    assert_eq!(spec.schema.width, Some(16));
    let names: Vec<_> = spec.schema.fields.iter().map(|f| f.name.as_str()).collect();
    // `maker` has no signer / writable flag → no meta rule; it appears on the
    // PDA and has_one rules instead, which come last.
    assert_eq!(
        names,
        [
            "data.discriminator",
            "data.amount",
            "accounts.escrow",
            "accounts.taker",
            "accounts.escrow.pubkey",
            "accounts.escrow.maker"
        ]
    );
}

#[test]
fn signed_take_passes() {
    for idl in [v30(), legacy()] {
        let spec = instruction_spec(&idl, "take").unwrap();
        let ctx = photo(&spec, &take(TAKE, true, true));
        assert_eq!(
            ctx.read("data.amount"),
            &conformance_lang::Slot::known("70")
        );
        let report = eval_schema(&spec.schema, &ctx, None);
        // nothing fails; without the escrow's photo and the PDA step, the
        // has_one and the PDA rule are open
        assert!(report.fails().next().is_none(), "{:?}", report.findings);
        assert!(
            report
                .findings
                .iter()
                .all(|f| f.field == "accounts.escrow.maker" || f.field == "accounts.escrow.pubkey"),
            "{:?}",
            report.findings
        );
    }
}

/// Missing signer: `taker` did not sign.
#[test]
fn unsigned_taker_fails_on_taker_is_signer() {
    let spec = instruction_spec(&legacy(), "take").unwrap();
    let report = eval_schema(&spec.schema, &photo(&spec, &take(TAKE, true, false)), None);
    let fails = fails(&report);
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "accounts.taker");
    assert!(
        fails[0].message.contains("`is_signer`"),
        "{}",
        fails[0].message
    );
}

/// Non-writable write target: `escrow` passed read-only.
#[test]
fn readonly_escrow_fails_on_escrow_is_writable() {
    let spec = instruction_spec(&v30(), "take").unwrap();
    let report = eval_schema(&spec.schema, &photo(&spec, &take(TAKE, false, true)), None);
    let fails = fails(&report);
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "accounts.escrow");
    assert!(
        fails[0].message.contains("`is_writable`"),
        "{}",
        fails[0].message
    );
}

/// Another instruction's discriminator: the `when` does not fire, so the
/// unsigned taker is not a Fail. The one Fail is `data.discriminator ∈ {take}`
/// itself — this Schema is `take`'s; the photo is not a `take`.
#[test]
fn wrong_discriminator_does_not_fire_account_rules() {
    let spec = instruction_spec(&v30(), "take").unwrap();
    let report = eval_schema(
        &spec.schema,
        &photo(&spec, &take([0; 8], false, false)),
        None,
    );
    let fails = fails(&report);
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "data.discriminator");
    assert!(report
        .findings
        .iter()
        .all(|f| !f.field.starts_with("accounts.")));
}

/// `relations` is checked (see the has_one tests); the PDA seeds still need
/// hashing in Eval, so `pdas` stays parsed only.
#[test]
fn relations_and_pdas_are_parsed() {
    let spec = instruction_spec(&v30(), "take").unwrap();
    assert_eq!(
        spec.relations,
        [Relation {
            account: "escrow".into(),
            field: "maker".into()
        }]
    );
    assert_eq!(
        spec.pdas,
        [PdaSpec {
            account: "escrow".into(),
            seeds: vec![
                r#"{"kind":"const","value":[101,115,99,114,111,119]}"#.into(),
                r#"{"kind":"account","path":"maker"}"#.into(),
            ],
        }]
    );

    let old = instruction_spec(&legacy(), "take").unwrap();
    assert!(old.relations.is_empty());
    assert_eq!(
        old.pdas,
        [PdaSpec {
            account: "escrow".into(),
            seeds: vec![
                r#"{"kind":"const","type":"string","value":"escrow"}"#.into(),
                r#"{"kind":"account","path":"maker","type":"publicKey"}"#.into(),
            ],
        }]
    );
}

/// Composite account groups flatten to `group.inner`; optional accounts get no rule.
#[test]
fn nested_account_groups_flatten() {
    let idl = json!({
        "address": "Grp1111111111111111111111111111111111111111",
        "metadata": { "name": "grp", "version": "0.1.0", "spec": "0.1.0" },
        "instructions": [{
            "name": "swap",
            "discriminator": [7, 7, 7, 7, 7, 7, 7, 7],
            "accounts": [
                { "name": "pool", "accounts": [
                    { "name": "vault", "writable": true },
                    { "name": "authority", "signer": true, "relations": ["vault"] }
                ] },
                { "name": "user", "signer": true },
                { "name": "referrer", "signer": true, "optional": true }
            ],
            "args": []
        }]
    });
    let spec = instruction_spec(&idl, "swap").unwrap();
    assert_eq!(
        spec.account_names,
        ["pool.vault", "pool.authority", "user", "referrer"]
    );
    assert_eq!(
        spec.relations,
        [Relation {
            account: "pool.vault".into(),
            field: "authority".into()
        }]
    );
    assert!(!spec
        .schema
        .fields
        .iter()
        .any(|f| f.name == "accounts.referrer"));

    let ix = Instruction {
        program_id: [9; 32],
        accounts: vec![
            meta(1, false, true),
            meta(2, false, false),
            meta(3, true, false),
            meta(9, false, false),
        ],
        data: vec![7; 8],
    };
    let report = eval_schema(&spec.schema, &photo(&spec, &ix), None);
    let fails = fails(&report);
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "accounts.pool.authority");
    assert!(
        fails[0].message.contains("`is_signer`"),
        "{}",
        fails[0].message
    );
}

#[test]
fn missing_instruction_is_an_error() {
    assert_eq!(
        instruction_spec(&v30(), "make").unwrap_err(),
        IdlError::MissingInstruction("make".into())
    );
}

/// `has_one = maker`: the escrow's stored `maker` must be the `maker`
/// account's address. The holder's photo rides inside the instruction photo.
fn take_with_escrow_photo(stored_maker: [u8; 32]) -> (InstructionSpec, ValueCtx) {
    let spec = instruction_spec(&v30(), "take").unwrap();
    let ix = take(TAKE, true, true);
    let escrow = ValueCtx::default().lit(
        "maker",
        bs58::encode(stored_maker).into_string(),
    );
    let names: Vec<&str> = spec.account_names.iter().map(String::as_str).collect();
    let photo = observe_instruction(
        &spec.data_codecs,
        &spec.data_layouts,
        &ix,
        &names,
        &[Some(escrow), None, None],
    );
    (spec, photo)
}

#[test]
fn has_one_mismatch_fails_on_the_stored_field() {
    // the maker account is meta byte 2; the escrow claims someone else
    let (spec, photo) = take_with_escrow_photo([7; 32]);
    let report = eval_schema(&spec.schema, &photo, None);
    let fails = fails(&report);
    assert_eq!(fails.len(), 1, "{:?}", report.findings);
    assert_eq!(fails[0].field, "accounts.escrow.maker");
    assert!(fails[0].message.contains("eq_field"), "{}", fails[0].message);
}

#[test]
fn has_one_match_passes_and_an_unattached_photo_cannot_tell() {
    let (spec, matched) = take_with_escrow_photo([2; 32]);
    assert!(fails(&eval_schema(&spec.schema, &matched, None)).is_empty());

    // no escrow photo attached: the left side was never looked at
    let spec = instruction_spec(&v30(), "take").unwrap();
    let plain = photo(&spec, &take(TAKE, true, true));
    let report = eval_schema(&spec.schema, &plain, None);
    assert!(
        fails(&report).is_empty(),
        "unobserved is not Fail: {:?}",
        report.findings
    );
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.field == "accounts.escrow.maker" && f.message.contains("unobserved")),
        "{:?}",
        report.findings
    );
}

/// Another instruction's photo does not wake this rule: the `when` gate reads
/// the tag.
#[test]
fn has_one_sleeps_under_another_discriminator() {
    let spec = instruction_spec(&v30(), "take").unwrap();
    let other = take([0; 8], true, true);
    let photo = photo(&spec, &other);
    let report = eval_schema(&spec.schema, &photo, None);
    assert!(report
        .findings
        .iter()
        .all(|f| f.field != "accounts.escrow.maker" || f.kind != conformance_lang::FindingKind::Fail));
}

/// The PDA rule: the escrow's address must be the one its seeds derive —
/// `["escrow", maker]` under this program. `observe_pdas` writes the ghost
/// field; `eq_field` does the rest.
fn take_at(escrow_pubkey: [u8; 32]) -> (InstructionSpec, ValueCtx) {
    let spec = instruction_spec(&v30(), "take").unwrap();
    let mut data = TAKE.to_vec();
    data.extend_from_slice(&70u64.to_le_bytes());
    let ix = Instruction {
        program_id: [9; 32],
        accounts: vec![
            AccountMeta { pubkey: escrow_pubkey, is_signer: false, is_writable: true },
            meta(2, false, false),
            meta(3, true, true),
        ],
        data,
    };
    let names: Vec<&str> = spec.account_names.iter().map(String::as_str).collect();
    let photo = observe_instruction(&spec.data_codecs, &spec.data_layouts, &ix, &names, &[]);
    let photo = solana_idl::observe_pdas(&spec, photo);
    (spec, photo)
}

fn derived_escrow() -> [u8; 32] {
    solana_idl::find_program_address(&[b"escrow", &[2u8; 32]], &[9; 32]).unwrap()
}

#[test]
fn an_escrow_at_its_derived_address_passes_the_pda_rule() {
    let (spec, photo) = take_at(derived_escrow());
    let report = eval_schema(&spec.schema, &photo, None);
    assert!(
        report.fails().next().is_none(),
        "{:?}",
        report.findings
    );
    // the ghost is there — under its writer's namespace, not a message name
    let ghost = solana_idl::pda_ns(&spec.pdas[0]).key("address");
    assert!(ghost.starts_with('#'), "{ghost}");
    assert!(photo.root.fields.contains_key(&ghost));
}

#[test]
fn an_escrow_at_the_wrong_address_fails_the_pda_rule() {
    let (spec, photo) = take_at([1; 32]);
    let report = eval_schema(&spec.schema, &photo, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "accounts.escrow.pubkey");
    let ghost = solana_idl::pda_ns(&spec.pdas[0]).key("address");
    assert!(fails[0].message.contains(&ghost), "{}", fails[0].message);
}

/// Different seeds derive different addresses; the derivation is stable.
#[test]
fn the_derivation_is_stable_and_seed_sensitive() {
    assert_eq!(derived_escrow(), derived_escrow());
    let other = solana_idl::find_program_address(&[b"escrow", &[3u8; 32]], &[9; 32]).unwrap();
    assert_ne!(derived_escrow(), other);
    let other_program = solana_idl::find_program_address(&[b"escrow", &[2u8; 32]], &[8; 32]).unwrap();
    assert_ne!(derived_escrow(), other_program);
}

/// About half of all hashes land on the curve; the walk must step past them.
/// Hunt a seed whose bump-255 hash is on-curve, and require the derivation to
/// have walked on to a lower bump.
#[test]
fn the_bump_walks_past_on_curve_hashes() {
    use sha2::{Digest, Sha256};
    for i in 0u32..64 {
        let seed = i.to_le_bytes();
        let mut hasher = Sha256::new();
        hasher.update(seed);
        hasher.update([255u8]);
        hasher.update([9; 32]);
        hasher.update(b"ProgramDerivedAddress");
        let first: [u8; 32] = hasher.finalize().into();
        let on_curve = curve25519_dalek::edwards::CompressedEdwardsY(first)
            .decompress()
            .is_some();
        if on_curve {
            let derived = solana_idl::find_program_address(&[&seed], &[9; 32]).unwrap();
            assert_ne!(derived, first, "an on-curve hash is not an address");
            return;
        }
    }
    panic!("no on-curve first hash in 64 tries: statistically broken");
}

/// A seed the step cannot read leaves the rule open — it never derives from
/// a guess. Tampered photo: the maker's pubkey is not base58 of 32 bytes.
#[test]
fn an_unreadable_seed_leaves_the_pda_rule_open() {
    let (spec, photo) = take_at([1; 32]); // wrong address on purpose
    let mut tampered = photo.clone();
    if let Some(conformance_lang::Slot::Present(conformance_lang::Partial::Object(m))) =
        tampered.root.fields.get_mut("accounts.maker")
    {
        m.fields
            .insert("pubkey".into(), conformance_lang::Slot::known("not-base58!"));
    } else {
        panic!("the photo shape changed");
    }
    let ghost = solana_idl::pda_ns(&spec.pdas[0]).key("address");
    tampered.root.fields.remove(&ghost);
    let rederived = solana_idl::observe_pdas(&spec, tampered);
    assert!(
        !rederived.root.fields.contains_key(&ghost),
        "an unreadable seed must not derive an address"
    );
    let report = eval_schema(&spec.schema, &rederived, None);
    assert!(
        report.fails().all(|f| f.field != "accounts.escrow.pubkey"),
        "open, never a guess: {}",
        report.fail_summary()
    );
}
