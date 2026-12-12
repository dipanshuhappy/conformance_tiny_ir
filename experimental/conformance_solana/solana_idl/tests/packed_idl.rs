//! B3: every field has a `Layout`, so `observe_packed` seats what the fixed
//! camera cannot (`option` / `string` shift every later field).

use conformance_lang::{eval_schema, AbsVal, ValueCtx};
use serde_json::{json, Value};
use solana_idl::account_spec;
use solana_observe::{observe_account, observe_packed, Codec, Layout};

const DISC: [u8; 8] = [5, 5, 5, 5, 5, 5, 5, 5];

fn idl() -> Value {
    json!({
        "address": "Pack111111111111111111111111111111111111111",
        "metadata": { "name": "pack", "version": "0.1.0", "spec": "0.1.0" },
        "accounts": [
            { "name": "Vault", "discriminator": DISC },
            { "name": "Odd", "discriminator": [6, 6, 6, 6, 6, 6, 6, 6] }
        ],
        "types": [
            { "name": "Vault", "type": { "kind": "struct", "fields": [
                { "name": "owner", "type": "pubkey" },
                { "name": "count", "type": { "option": "u64" } },
                { "name": "memo", "type": "string" },
                { "name": "flag", "type": "bool" }
            ] } },
            { "name": "Odd", "type": { "kind": "struct", "fields": [
                { "name": "a", "type": "u8" },
                { "name": "m", "type": { "hashMap": ["u8", "u8"] } },
                { "name": "b", "type": "u8" }
            ] } }
        ]
    })
}

fn vault_bytes(count: Option<u64>, memo: &str, flag: bool) -> Vec<u8> {
    let mut b = DISC.to_vec();
    b.extend_from_slice(&[7u8; 32]);
    match count {
        None => b.push(0),
        Some(n) => {
            b.push(1);
            b.extend_from_slice(&n.to_le_bytes());
        }
    }
    b.extend_from_slice(&(memo.len() as u32).to_le_bytes());
    b.extend_from_slice(memo.as_bytes());
    b.push(u8::from(flag));
    b
}

fn geometry(ctx: &ValueCtx, name: &str) -> (usize, usize) {
    let w = &ctx.wire[name];
    (w.pos.unwrap(), w.len.unwrap())
}

#[test]
fn layouts_cover_every_field() {
    let spec = account_spec(&idl(), "Vault").unwrap();
    assert_eq!(spec.schema.width, None);
    assert_eq!(
        spec.layouts,
        vec![
            ("discriminator".to_string(), Layout::Fixed(8)),
            ("owner".to_string(), Layout::Fixed(32)),
            (
                "count".to_string(),
                Layout::Option(Box::new(Layout::Fixed(8)))
            ),
            ("memo".to_string(), Layout::String),
            ("flag".to_string(), Layout::Fixed(1)),
        ]
    );
    assert_eq!(spec.codecs.0["count"], Codec::U64Le);
    assert_eq!(spec.codecs.0["flag"], Codec::Bool);
}

/// `count = Some` is 8 bytes wider than `None`: `flag` seats 8 bytes later.
#[test]
fn option_some_shifts_flag() {
    let spec = account_spec(&idl(), "Vault").unwrap();
    let none = observe_packed(&spec.codecs, &spec.layouts, &vault_bytes(None, "hi", true));
    let some = observe_packed(
        &spec.codecs,
        &spec.layouts,
        &vault_bytes(Some(42), "hi", true),
    );

    assert_eq!(geometry(&none, "count"), (41, 1));
    assert_eq!(geometry(&none, "memo"), (42, 6));
    assert_eq!(geometry(&none, "flag"), (48, 1));
    assert_eq!(geometry(&some, "count"), (41, 9));
    assert_eq!(geometry(&some, "flag"), (56, 1));

    assert_eq!(none.values["count"], AbsVal::Absent);
    assert_eq!(some.values["count"], AbsVal::known("42"));
    for ctx in [&none, &some] {
        assert_eq!(
            ctx.values["owner"],
            AbsVal::known(bs58::encode([7u8; 32]).into_string())
        );
        assert_eq!(ctx.values["memo"], AbsVal::known("hi"));
        assert_eq!(ctx.values["flag"], AbsVal::known("true"));
        let report = eval_schema(&spec.schema, ctx, None);
        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }
}

#[test]
fn packed_wrong_discriminator_fails_on_discriminator() {
    let spec = account_spec(&idl(), "Vault").unwrap();
    let mut bytes = vault_bytes(None, "", false);
    bytes[0] = 0;
    let report = eval_schema(
        &spec.schema,
        &observe_packed(&spec.codecs, &spec.layouts, &bytes),
        None,
    );
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "discriminator");
}

/// A fully fixed account: both cameras seat and read the same.
#[test]
fn fixed_account_cameras_agree() {
    let idl: Value = serde_json::from_str(include_str!("fixtures/vault.json")).unwrap();
    let spec = account_spec(&idl, "Vault").unwrap();
    assert_eq!(
        spec.layouts,
        vec![
            ("discriminator".to_string(), Layout::Fixed(8)),
            ("owner".to_string(), Layout::Fixed(32)),
            ("balance".to_string(), Layout::Fixed(8)),
        ]
    );
    let mut bytes = vec![211, 8, 232, 43, 2, 152, 117, 119];
    bytes.extend_from_slice(&[1u8; 32]);
    bytes.extend_from_slice(&9u64.to_le_bytes());
    let fixed = observe_account(&spec.schema, &spec.codecs, &bytes);
    let packed = observe_packed(&spec.codecs, &spec.layouts, &bytes);
    assert_eq!(fixed.values, packed.values);
    for name in ["discriminator", "owner", "balance"] {
        assert_eq!(geometry(&fixed, name), geometry(&packed, name), "{name}");
    }
    let report = eval_schema(&spec.schema, &packed, None);
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

/// An unsupported type (`hashMap`) leaves its field unobserved and stops the
/// layouts there (a later layout could not be seated); the field list is whole.
#[test]
fn unsupported_type_stops_layouts_not_the_schema() {
    let spec = account_spec(&idl(), "Odd").unwrap();
    let names: Vec<_> = spec.schema.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["discriminator", "a", "m", "b"]);
    let layout_names: Vec<_> = spec.layouts.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(layout_names, ["discriminator", "a"]);
    assert_eq!(spec.schema.width, None);

    let ctx = observe_packed(
        &spec.codecs,
        &spec.layouts,
        &[6, 6, 6, 6, 6, 6, 6, 6, 1, 0, 0, 0, 0, 2],
    );
    assert_eq!(ctx.values["a"], AbsVal::known("1"));
    assert!(!ctx.values.contains_key("m"));
    assert!(!ctx.values.contains_key("b"));
    assert!(eval_schema(&spec.schema, &ctx, None).findings.is_empty());
}
