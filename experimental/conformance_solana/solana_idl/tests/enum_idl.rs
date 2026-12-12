//! B1: IDL enums. Unit-only → 1 byte, `Codec::Enum`, `one_of` of the variant
//! indices (a free invariant from the IDL). Data-carrying → `Layout::Enum`.

use conformance_lang::{eval_schema, AbsVal, Invariant, Schema};
use serde_json::{json, Value};
use solana_idl::account_spec;
use solana_observe::{observe_account, observe_packed, Codec, Layout};

fn idl() -> Value {
    json!({
        "address": "Enum111111111111111111111111111111111111111",
        "metadata": { "name": "enums", "version": "0.1.0", "spec": "0.1.0" },
        "accounts": [
            { "name": "Order", "discriminator": [1, 1, 1, 1, 1, 1, 1, 1] },
            { "name": "Fill", "discriminator": [2, 2, 2, 2, 2, 2, 2, 2] }
        ],
        "types": [
            { "name": "Order", "type": { "kind": "struct", "fields": [
                { "name": "side", "type": { "defined": { "name": "Side" } } },
                { "name": "qty", "type": "u64" }
            ] } },
            { "name": "Side", "type": { "kind": "enum", "variants": [
                { "name": "Bid" }, { "name": "Ask" }
            ] } },
            { "name": "Fill", "type": { "kind": "struct", "fields": [
                { "name": "state", "type": { "defined": { "name": "State" } } },
                { "name": "flag", "type": "bool" }
            ] } },
            { "name": "State", "type": { "kind": "enum", "variants": [
                { "name": "Open" },
                { "name": "Filled", "fields": [{ "name": "price", "type": "u64" }] },
                { "name": "Partial", "fields": ["u32", "pubkey"] }
            ] } }
        ]
    })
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

fn invariants(schema: &Schema, name: &str) -> String {
    format!(
        "{:?}",
        schema
            .fields
            .iter()
            .find(|f| f.name == name)
            .unwrap()
            .invariants
    )
}

fn order_bytes(side: u8, qty: u64) -> Vec<u8> {
    let mut b = vec![1u8; 8];
    b.push(side);
    b.extend_from_slice(&qty.to_le_bytes());
    b
}

#[test]
fn unit_enum_is_one_byte_with_variant_indices() {
    let spec = account_spec(&idl(), "Order").unwrap();
    assert_eq!(geometry(&spec.schema, "side"), Some((9, 1)));
    assert_eq!(geometry(&spec.schema, "qty"), Some((10, 8)));
    assert_eq!(spec.schema.width, Some(17));
    assert_eq!(spec.codecs.0["side"], Codec::Enum);
    assert_eq!(
        invariants(&spec.schema, "side"),
        format!("{:?}", [Invariant::OneOf(vec!["0".into(), "1".into()])])
    );
    assert_eq!(spec.layouts[1], ("side".to_string(), Layout::Fixed(1)));

    let ctx = observe_account(&spec.schema, &spec.codecs, &order_bytes(1, 5));
    assert_eq!(ctx.values["side"], AbsVal::known("1"));
    let report = eval_schema(&spec.schema, &ctx, None);
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

/// Byte = `variants.len()` (2): exactly one Fail, on `side`, in both cameras.
/// A unit-only enum is always one byte, so the packed camera reads the index
/// too (it is Known-illegal, not an unreadable tag).
#[test]
fn unit_enum_out_of_range_fails_on_side() {
    let spec = account_spec(&idl(), "Order").unwrap();
    let bytes = order_bytes(2, 5);
    for ctx in [
        observe_account(&spec.schema, &spec.codecs, &bytes),
        observe_packed(&spec.codecs, &spec.layouts, &bytes),
    ] {
        let report = eval_schema(&spec.schema, &ctx, None);
        let fails: Vec<_> = report.fails().collect();
        assert_eq!(fails.len(), 1, "{}", report.fail_summary());
        assert_eq!(fails[0].field, "side");
        assert!(fails[0].message.contains("oneOf"), "{}", fails[0].message);
    }
}

/// Named-struct and tuple variants → `Layout::Enum`; the field's width is
/// data-dependent, so the fixed layout stops at `state`.
#[test]
fn data_enum_is_a_layout_and_stops_the_fixed_prefix() {
    let spec = account_spec(&idl(), "Fill").unwrap();
    assert_eq!(spec.schema.width, None);
    assert_eq!(geometry(&spec.schema, "state"), None);
    assert_eq!(geometry(&spec.schema, "flag"), None);
    assert_eq!(invariants(&spec.schema, "state"), "[]");
    assert_eq!(
        spec.layouts[1],
        (
            "state".to_string(),
            Layout::Enum(vec![
                ("Open".to_string(), Layout::Struct(vec![])),
                (
                    "Filled".to_string(),
                    Layout::Struct(vec![("price".to_string(), Layout::Fixed(8))])
                ),
                (
                    "Partial".to_string(),
                    Layout::Struct(vec![
                        ("0".to_string(), Layout::Fixed(4)),
                        ("1".to_string(), Layout::Fixed(32)),
                    ])
                ),
            ])
        )
    );
    assert_eq!(spec.codecs.0["state.Filled.price"], Codec::U64Le);
    assert_eq!(spec.codecs.0["state.Partial.0"], Codec::U32Le);
    assert_eq!(spec.codecs.0["state.Partial.1"], Codec::Pubkey);
}

#[test]
fn data_enum_variants_decode_through_observe_packed() {
    let spec = account_spec(&idl(), "Fill").unwrap();
    let photo = |payload: &[u8]| {
        let mut b = vec![2u8; 8];
        b.extend_from_slice(payload);
        b.push(1);
        observe_packed(&spec.codecs, &spec.layouts, &b)
    };
    let pos = |ctx: &conformance_lang::ValueCtx, k: &str| ctx.wire[k].pos.unwrap();

    let open = photo(&[0]);
    assert_eq!(open.values["state"], AbsVal::known("0"));
    assert_eq!(pos(&open, "flag"), 10);

    let mut filled = vec![1u8];
    filled.extend_from_slice(&500u64.to_le_bytes());
    let filled = photo(&filled);
    let record = |pairs: &[(&str, AbsVal)]| {
        AbsVal::Record(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        )
    };
    assert_eq!(
        filled.values["state"],
        record(&[
            ("variant", AbsVal::known("1")),
            ("price", AbsVal::known("500"))
        ])
    );
    assert_eq!(pos(&filled, "flag"), 18);

    let mut partial = vec![2u8];
    partial.extend_from_slice(&7u32.to_le_bytes());
    partial.extend_from_slice(&[0u8; 32]);
    let partial = photo(&partial);
    assert_eq!(
        partial.values["state"],
        record(&[
            ("variant", AbsVal::known("2")),
            ("0", AbsVal::known("7")),
            ("1", AbsVal::known("11111111111111111111111111111111")),
        ])
    );
    assert_eq!(pos(&partial, "flag"), 46);
    assert_eq!(partial.values["flag"], AbsVal::known("true"));

    let report = eval_schema(&spec.schema, &partial, None);
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}
