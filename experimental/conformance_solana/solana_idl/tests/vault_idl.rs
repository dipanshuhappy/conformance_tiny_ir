use conformance_lang::{eval_schema, AbsVal, FindingKind, Schema};
use serde_json::Value;
use solana_idl::{account_schema, IdlError};
use solana_observe::observe_account;

const VAULT_DISCRIMINATOR: [u8; 8] = [211, 8, 232, 43, 2, 152, 117, 119];

fn idl() -> Value {
    serde_json::from_str(include_str!("fixtures/vault.json")).unwrap()
}

/// Kernel-facing geometry: (1-based pos, len).
fn geometry(schema: &Schema, name: &str) -> Option<(usize, usize)> {
    let w = schema.fields.iter().find(|f| f.name == name)?.wire.as_ref()?;
    Some((w.pos?, w.len?))
}

fn vault_bytes(discriminator: [u8; 8], balance: u64) -> Vec<u8> {
    let mut b = vec![0u8; 48];
    b[0..8].copy_from_slice(&discriminator);
    b[8..40].fill(0x07);
    b[40..48].copy_from_slice(&balance.to_le_bytes());
    b
}

#[test]
fn vault_offsets() {
    let (schema, _) = account_schema(&idl(), "Vault").unwrap();
    let names: Vec<_> = schema.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["discriminator", "owner", "balance"]);
    // byte 0..8, 8..40, 40..48 → 1-based pos 1, 9, 41.
    assert_eq!(geometry(&schema, "discriminator"), Some((1, 8)));
    assert_eq!(geometry(&schema, "owner"), Some((9, 32)));
    assert_eq!(geometry(&schema, "balance"), Some((41, 8)));
    assert_eq!(schema.width, Some(48));
}

#[test]
fn vault_bytes_pass() {
    let (schema, codecs) = account_schema(&idl(), "Vault").unwrap();
    let ctx = observe_account(&schema, &codecs, &vault_bytes(VAULT_DISCRIMINATOR, 500));
    assert_eq!(ctx.values["balance"], AbsVal::known("500"));
    let report = eval_schema(&schema, &ctx, None);
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

#[test]
fn wrong_discriminator_fails_on_discriminator() {
    let (schema, codecs) = account_schema(&idl(), "Vault").unwrap();
    let ctx = observe_account(&schema, &codecs, &vault_bytes([1, 2, 3, 4, 5, 6, 7, 8], 500));
    let report = eval_schema(&schema, &ctx, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "discriminator");
    assert!(fails[0].message.contains("oneOf"), "{}", fails[0].message);
}

/// `option` (Borsh None = 1 byte) stops the fixed layout: `tip` and every
/// later field are unobserved, even the fixed-width `count`.
#[test]
fn option_stops_fixed_layout() {
    let (schema, codecs) = account_schema(&idl(), "Note").unwrap();
    assert_eq!(schema.width, None);
    assert_eq!(geometry(&schema, "author"), Some((9, 32)));
    for name in ["tip", "count", "memo"] {
        assert_eq!(geometry(&schema, name), None, "{name}");
        assert!(!codecs.0.contains_key(name), "{name}");
    }
    let mut bytes = vec![0u8; 60];
    bytes[0..8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    let ctx = observe_account(&schema, &codecs, &bytes);
    for name in ["tip", "count", "memo"] {
        assert!(!ctx.values.contains_key(name), "{name} must stay unobserved");
    }
    let report = eval_schema(&schema, &ctx, None);
    assert!(report.ok(), "{}", report.fail_summary());
    assert!(!report.findings.iter().any(|f| f.kind == FindingKind::Undecidable));
}

#[test]
fn missing_account_is_an_error() {
    assert_eq!(
        account_schema(&idl(), "Nope").unwrap_err(),
        IdlError::MissingAccount("Nope".into())
    );
}

/// Signed integers and floats decode as decimal, not hex.
#[test]
fn signed_and_float_fields_decode_as_numbers() {
    let idl: Value = serde_json::json!({
        "accounts": [{ "name": "Gauge", "discriminator": [9, 9, 9, 9, 9, 9, 9, 9] }],
        "types": [{
            "name": "Gauge",
            "type": { "kind": "struct", "fields": [
                { "name": "delta", "type": "i64" },
                { "name": "ratio", "type": "f32" }
            ] }
        }]
    });
    let (schema, codecs) = account_schema(&idl, "Gauge").unwrap();
    assert_eq!(geometry(&schema, "delta"), Some((9, 8)));
    assert_eq!(geometry(&schema, "ratio"), Some((17, 4)));
    assert_eq!(schema.width, Some(20));
    let mut bytes = vec![9u8; 8];
    bytes.extend_from_slice(&(-42i64).to_le_bytes());
    bytes.extend_from_slice(&0.5f32.to_le_bytes());
    let ctx = observe_account(&schema, &codecs, &bytes);
    assert_eq!(ctx.values["delta"], AbsVal::known("-42"));
    assert_eq!(ctx.values["ratio"], AbsVal::known("0.5"));
    assert!(eval_schema(&schema, &ctx, None).findings.is_empty());
}
