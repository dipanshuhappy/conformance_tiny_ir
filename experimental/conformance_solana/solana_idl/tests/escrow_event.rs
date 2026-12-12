//! B6: `events[]` → `EventSpec`. `Taken { escrow: pubkey, amount: u64 }`;
//! legacy discriminator `sha256("event:Taken")[..8]`. The log camera itself
//! is a live camera (TODO.md); here the payload bytes are given.

use conformance_lang::{eval_schema, Schema};
use serde_json::Value;
use solana_idl::{event_spec, IdlError};
use solana_observe::{observe_account, observe_packed, Layout};

/// `sha256("event:Taken")[..8]` = `c9f8f880aa50eaf9`.
const TAKEN: [u8; 8] = [201, 248, 248, 128, 170, 80, 234, 249];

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

fn taken_bytes(discriminator: [u8; 8]) -> Vec<u8> {
    let mut b = discriminator.to_vec();
    b.extend_from_slice(&[4u8; 32]);
    b.extend_from_slice(&70u64.to_le_bytes());
    b
}

#[test]
fn v30_and_legacy_taken_are_the_same_spec() {
    let a = event_spec(&v30(), "Taken").unwrap();
    let b = event_spec(&legacy(), "Taken").unwrap();
    assert_eq!(format!("{:?}", a.schema), format!("{:?}", b.schema));
    assert_eq!(a.codecs.0, b.codecs.0);
    assert_eq!(a.layouts, b.layouts);

    let listed: Vec<u8> = v30()["events"][0]["discriminator"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_u64().unwrap() as u8)
        .collect();
    assert_eq!(listed, TAKEN);
    assert_eq!(
        format!("{:?}", b.schema.fields[0].invariants),
        r#"[OneOf(["c9f8f880aa50eaf9"])]"#
    );
}

#[test]
fn taken_offsets() {
    let spec = event_spec(&legacy(), "Taken").unwrap();
    assert_eq!(geometry(&spec.schema, "discriminator"), Some((1, 8)));
    assert_eq!(geometry(&spec.schema, "escrow"), Some((9, 32)));
    assert_eq!(geometry(&spec.schema, "amount"), Some((41, 8)));
    assert_eq!(spec.schema.width, Some(48));
    assert_eq!(
        spec.layouts,
        vec![
            ("discriminator".to_string(), Layout::Fixed(8)),
            ("escrow".to_string(), Layout::Fixed(32)),
            ("amount".to_string(), Layout::Fixed(8)),
        ]
    );
    let report = eval_schema(
        &spec.schema,
        &observe_account(&spec.schema, &spec.codecs, &taken_bytes(TAKEN)),
        None,
    );
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

/// Another event's payload read as `Taken`.
#[test]
fn wrong_event_discriminator_fails_on_discriminator() {
    let spec = event_spec(&v30(), "Taken").unwrap();
    let bytes = taken_bytes([1; 8]);
    for ctx in [
        observe_account(&spec.schema, &spec.codecs, &bytes),
        observe_packed(&spec.codecs, &spec.layouts, &bytes),
    ] {
        let report = eval_schema(&spec.schema, &ctx, None);
        let fails: Vec<_> = report.fails().collect();
        assert_eq!(fails.len(), 1, "{}", report.fail_summary());
        assert_eq!(fails[0].field, "discriminator");
    }
}

#[test]
fn missing_event_is_an_error() {
    assert_eq!(
        event_spec(&v30(), "Made").unwrap_err(),
        IdlError::MissingEvent("Made".into())
    );
}
