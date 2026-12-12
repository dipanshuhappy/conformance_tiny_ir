//! B4: the same Escrow program as a 0.30+ IDL and a legacy (< 0.30) IDL →
//! the same `AccountSpec`. Legacy has no discriminator in the file; it is
//! `sha256("account:Escrow")[..8]`, which equals the 0.30 listed bytes.

use std::collections::BTreeSet;

use conformance_lang::{eval_schema, FindingKind, Schema};
use serde_json::Value;
use solana_idl::{account_spec, AccountSpec, Serialization};
use solana_observe::{observe_account, observe_packed, Codec, Layout};

/// `sha256("account:Escrow")[..8]` = `1fd57bbbba16da9b`.
const ESCROW_DISCRIMINATOR: [u8; 8] = [31, 213, 123, 187, 186, 22, 218, 155];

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

fn assert_same_account(a: &AccountSpec, b: &AccountSpec) {
    assert_eq!(a.schema.name, b.schema.name);
    assert_eq!(a.schema.width, b.schema.width);
    assert_eq!(a.schema.fields.len(), b.schema.fields.len());
    for (x, y) in a.schema.fields.iter().zip(&b.schema.fields) {
        assert_eq!(format!("{x:?}"), format!("{y:?}"), "field `{}`", x.name);
    }
    assert_eq!(a.codecs.0, b.codecs.0);
    assert_eq!(a.layouts, b.layouts);
    assert_eq!(a.serialization, b.serialization);
}

fn escrow_bytes(status: u8, memo: Option<&str>) -> Vec<u8> {
    let mut b = ESCROW_DISCRIMINATOR.to_vec();
    b.extend_from_slice(&[1u8; 32]);
    b.extend_from_slice(&[2u8; 32]);
    b.extend_from_slice(&1_000u64.to_le_bytes());
    b.push(status);
    b.extend_from_slice(&25u16.to_le_bytes());
    b.extend_from_slice(&1_700_000_000i64.to_le_bytes());
    match memo {
        None => b.push(0),
        Some(s) => {
            b.push(1);
            b.extend_from_slice(&(s.len() as u32).to_le_bytes());
            b.extend_from_slice(s.as_bytes());
        }
    }
    b
}

#[test]
fn v30_and_legacy_escrow_are_the_same_spec() {
    assert_same_account(
        &account_spec(&v30(), "Escrow").unwrap(),
        &account_spec(&legacy(), "Escrow").unwrap(),
    );
}

#[test]
fn legacy_discriminator_is_sha256_of_account_escrow() {
    let listed: Vec<u8> = v30()["accounts"][0]["discriminator"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b.as_u64().unwrap() as u8)
        .collect();
    assert_eq!(listed, ESCROW_DISCRIMINATOR);
    let spec = account_spec(&legacy(), "Escrow").unwrap();
    let disc = &spec.schema.fields[0];
    assert_eq!(disc.name, "discriminator");
    assert_eq!(
        format!("{:?}", disc.invariants),
        r#"[OneOf(["1fd57bbbba16da9b"])]"#
    );
}

#[test]
fn escrow_offsets_codecs_layouts() {
    let spec = account_spec(&legacy(), "Escrow").unwrap();
    assert_eq!(spec.serialization, Serialization::Borsh);
    let names: Vec<_> = spec.schema.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "discriminator",
            "maker",
            "mint_a",
            "amount",
            "status",
            "terms",
            "terms.fee_bps",
            "terms.expiry",
            "memo"
        ]
    );
    for (name, geo) in [
        ("discriminator", Some((1, 8))),
        ("maker", Some((9, 32))),
        ("mint_a", Some((41, 32))),
        ("amount", Some((73, 8))),
        ("status", Some((81, 1))),
        ("terms", None),
        ("terms.fee_bps", Some((82, 2))),
        ("terms.expiry", Some((84, 8))),
        ("memo", None),
    ] {
        assert_eq!(geometry(&spec.schema, name), geo, "{name}");
    }
    assert_eq!(spec.schema.width, None);
    let codecs: Vec<_> = spec
        .codecs
        .0
        .iter()
        .map(|(k, c)| (k.as_str(), *c))
        .collect();
    assert_eq!(
        codecs,
        [
            ("amount", Codec::U64Le),
            ("discriminator", Codec::Bytes),
            ("maker", Codec::Pubkey),
            ("mint_a", Codec::Pubkey),
            ("status", Codec::Enum),
            ("terms.expiry", Codec::I64Le),
            ("terms.fee_bps", Codec::U16Le),
        ]
    );
    assert_eq!(
        spec.layouts,
        vec![
            ("discriminator".to_string(), Layout::Fixed(8)),
            ("maker".to_string(), Layout::Fixed(32)),
            ("mint_a".to_string(), Layout::Fixed(32)),
            ("amount".to_string(), Layout::Fixed(8)),
            ("status".to_string(), Layout::Fixed(1)),
            (
                "terms".to_string(),
                Layout::Struct(vec![
                    ("fee_bps".to_string(), Layout::Fixed(2)),
                    ("expiry".to_string(), Layout::Fixed(8)),
                ])
            ),
            ("memo".to_string(), Layout::Option(Box::new(Layout::String))),
        ]
    );
}

/// Packed camera: memo None / Some both pass. The flat `terms.*` leaves are
/// the fixed camera's keys → Undecidable here, never Fail.
#[test]
fn escrow_photo_passes() {
    for idl in [v30(), legacy()] {
        let spec = account_spec(&idl, "Escrow").unwrap();
        for memo in [None, Some("gm")] {
            let ctx = observe_packed(&spec.codecs, &spec.layouts, &escrow_bytes(1, memo));
            let report = eval_schema(&spec.schema, &ctx, None);
            assert!(report.ok(), "{}", report.fail_summary());
            let undecidable: BTreeSet<_> = report
                .findings
                .iter()
                .filter(|f| f.kind == FindingKind::Undecidable)
                .map(|f| f.field.as_str())
                .collect();
            assert_eq!(
                undecidable,
                BTreeSet::from(["terms.fee_bps", "terms.expiry"])
            );
        }
    }
}

/// Status byte 3 (`Open, Filled, Cancelled`): one Fail on `status` in each camera.
#[test]
fn escrow_status_out_of_range_fails_on_status() {
    let spec = account_spec(&v30(), "Escrow").unwrap();
    let bytes = escrow_bytes(3, Some("gm"));
    for ctx in [
        observe_account(&spec.schema, &spec.codecs, &bytes),
        observe_packed(&spec.codecs, &spec.layouts, &bytes),
    ] {
        let report = eval_schema(&spec.schema, &ctx, None);
        let fails: Vec<_> = report.fails().collect();
        assert_eq!(fails.len(), 1, "{}", report.fail_summary());
        assert_eq!(fails[0].field, "status");
    }
}

/// Type confusion: a `Vault`-discriminated account read as an Escrow.
#[test]
fn escrow_wrong_discriminator_fails_on_discriminator() {
    let spec = account_spec(&legacy(), "Escrow").unwrap();
    let mut bytes = escrow_bytes(0, None);
    bytes[..8].copy_from_slice(&[211, 8, 232, 43, 2, 152, 117, 119]);
    let report = eval_schema(
        &spec.schema,
        &observe_packed(&spec.codecs, &spec.layouts, &bytes),
        None,
    );
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "discriminator");
}
