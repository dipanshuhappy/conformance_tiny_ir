//! B8: Codama root node (and a Shank IDL) → the same `AccountSpec` an Anchor
//! IDL gives. Codama names are camelCase; they map back to the Rust names
//! (`mintA` → `mint_a`, `escrow` → `Escrow`). No discriminator (native /
//! Shank) → no `discriminator` field, data at byte 0.

use conformance_lang::{eval_schema, Schema};
use serde_json::{json, Value};
use solana_idl::{account_spec, instruction_spec, AccountSpec, IdlError};
use solana_observe::{observe_account, observe_packed};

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

fn codama_root(account: Value, defined_types: Value) -> Value {
    json!({
        "kind": "rootNode",
        "standard": "codama",
        "version": "1.0.0",
        "program": {
            "kind": "programNode",
            "name": "native",
            "publicKey": "Nat1ve1111111111111111111111111111111111111",
            "accounts": [account],
            "definedTypes": defined_types
        }
    })
}

fn field(name: &str, ty: Value) -> Value {
    json!({ "kind": "structFieldTypeNode", "name": name, "type": ty })
}

fn number(format: &str) -> Value {
    json!({ "kind": "numberTypeNode", "format": format, "endian": "le" })
}

#[test]
fn codama_escrow_is_the_anchor_spec() {
    let codama: Value = serde_json::from_str(include_str!("fixtures/escrow_codama.json")).unwrap();
    let v30: Value = serde_json::from_str(include_str!("fixtures/escrow_v30.json")).unwrap();
    assert_same_account(
        &account_spec(&codama, "Escrow").unwrap(),
        &account_spec(&v30, "Escrow").unwrap(),
    );
}

/// No `discriminators[]`: the struct starts at byte 0 and nothing names the
/// account type (type confusion is not catchable from this IDL).
#[test]
fn codama_without_discriminator_starts_at_zero() {
    let root = codama_root(
        json!({
            "kind": "accountNode",
            "name": "counter",
            "data": { "kind": "structTypeNode", "fields": [
                field("count", number("u64")),
                field("authority", json!({ "kind": "publicKeyTypeNode" }))
            ] }
        }),
        json!([]),
    );
    let spec = account_spec(&root, "Counter").unwrap();
    let names: Vec<_> = spec.schema.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["count", "authority"]);
    assert_eq!(geometry(&spec.schema, "count"), Some((1, 8)));
    assert_eq!(geometry(&spec.schema, "authority"), Some((9, 32)));
    assert_eq!(spec.schema.width, Some(40));
}

/// `constantDiscriminatorNode` (1 byte, `05`) at offset 0 → `discriminator ∈ {"05"}`.
#[test]
fn codama_constant_discriminator_fails_on_discriminator() {
    let root = codama_root(
        json!({
            "kind": "accountNode",
            "name": "counter",
            "data": { "kind": "structTypeNode", "fields": [field("count", number("u32"))] },
            "discriminators": [{
                "kind": "constantDiscriminatorNode",
                "offset": 0,
                "constant": {
                    "kind": "constantValueNode",
                    "type": { "kind": "fixedSizeTypeNode", "size": 1, "type": { "kind": "bytesTypeNode" } },
                    "value": { "kind": "bytesValueNode", "data": "05", "encoding": "base16" }
                }
            }]
        }),
        json!([]),
    );
    let spec = account_spec(&root, "Counter").unwrap();
    assert_eq!(geometry(&spec.schema, "discriminator"), Some((1, 1)));
    assert_eq!(geometry(&spec.schema, "count"), Some((2, 4)));
    let ok = eval_schema(
        &spec.schema,
        &observe_account(&spec.schema, &spec.codecs, &[5, 1, 0, 0, 0]),
        None,
    );
    assert!(ok.findings.is_empty(), "{:?}", ok.findings);
    let bad = eval_schema(
        &spec.schema,
        &observe_account(&spec.schema, &spec.codecs, &[6, 1, 0, 0, 0]),
        None,
    );
    let fails: Vec<_> = bad.fails().collect();
    assert_eq!(fails.len(), 1, "{}", bad.fail_summary());
    assert_eq!(fails[0].field, "discriminator");
}

/// An unknown node kind leaves that field unobserved and stops the layouts;
/// the fields before it are read, the rest of the Schema is kept.
#[test]
fn codama_unknown_node_is_unobserved() {
    let root = codama_root(
        json!({
            "kind": "accountNode",
            "name": "odd",
            "data": { "kind": "structTypeNode", "fields": [
                field("level", json!({ "kind": "definedTypeLinkNode", "name": "level" })),
                field("table", json!({ "kind": "mapTypeNode" })),
                field("flag", json!({ "kind": "booleanTypeNode" }))
            ] }
        }),
        json!([{
            "kind": "definedTypeNode",
            "name": "level",
            "type": { "kind": "enumTypeNode", "variants": [
                { "kind": "enumEmptyVariantTypeNode", "name": "low" },
                { "kind": "enumEmptyVariantTypeNode", "name": "high" }
            ] }
        }]),
    );
    let spec = account_spec(&root, "Odd").unwrap();
    let names: Vec<_> = spec.schema.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["level", "table", "flag"]);
    let layout_names: Vec<_> = spec.layouts.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(layout_names, ["level"]);
    assert_eq!(geometry(&spec.schema, "table"), None);
    assert_eq!(geometry(&spec.schema, "flag"), None);

    // The enum before the unknown node still goes red.
    let report = eval_schema(
        &spec.schema,
        &observe_packed(&spec.codecs, &spec.layouts, &[2, 0, 1]),
        None,
    );
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "level");
}

/// Shank: legacy-shaped JSON, `metadata.origin: "shank"`, no discriminator;
/// instructions are SPL-style 1-byte tags (not in scope).
#[test]
fn shank_account_has_no_discriminator() {
    let idl = json!({
        "version": "0.1.0",
        "name": "counter",
        "instructions": [{ "name": "increment", "accounts": [], "args": [],
                           "discriminant": { "type": "u8", "value": 1 } }],
        "accounts": [{ "name": "Counter", "type": { "kind": "struct", "fields": [
            { "name": "count", "type": "u64" },
            { "name": "lastAuthority", "type": "publicKey" }
        ] } }],
        "metadata": { "origin": "shank", "address": "Cnt11111111111111111111111111111111111111111" }
    });
    let spec = account_spec(&idl, "Counter").unwrap();
    let names: Vec<_> = spec.schema.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["count", "last_authority"]);
    assert_eq!(geometry(&spec.schema, "count"), Some((1, 8)));
    assert_eq!(spec.schema.width, Some(40));
    assert!(matches!(
        instruction_spec(&idl, "increment"),
        Err(IdlError::Unsupported(_))
    ));
}
