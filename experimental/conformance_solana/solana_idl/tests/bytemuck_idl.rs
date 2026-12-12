//! B7: `"serialization": "bytemuck"` → `#[repr(C)]` offsets after the 8-byte
//! discriminator (the struct's own alignment applies from byte 8). Without the
//! marker the same fields are Borsh — reading zero-copy bytes with the Borsh
//! spec is the mis-decode the marker prevents.

use conformance_lang::{eval_schema, AbsVal, Schema};
use serde_json::{json, Value};
use solana_idl::{account_spec, Serialization};
use solana_observe::observe_account;

fn idl() -> Value {
    let abc = json!([
        { "name": "a", "type": "u8" },
        { "name": "b", "type": "u64" },
        { "name": "c", "type": "u16" }
    ]);
    json!({
        "address": "Zero111111111111111111111111111111111111111",
        "metadata": { "name": "zc", "version": "0.1.0", "spec": "0.1.0" },
        "accounts": [
            { "name": "Zc", "discriminator": [8, 8, 8, 8, 8, 8, 8, 8] },
            { "name": "Bc", "discriminator": [8, 8, 8, 8, 8, 8, 8, 8] },
            { "name": "Deep", "discriminator": [9, 9, 9, 9, 9, 9, 9, 9] },
            { "name": "Custom", "discriminator": [10, 10, 10, 10, 10, 10, 10, 10] }
        ],
        "types": [
            { "name": "Zc", "serialization": "bytemuck", "repr": { "kind": "c" },
              "type": { "kind": "struct", "fields": abc } },
            { "name": "Bc", "type": { "kind": "struct", "fields": abc } },
            { "name": "Deep", "serialization": "bytemuckunsafe", "repr": { "kind": "c" },
              "type": { "kind": "struct", "fields": [
                { "name": "a", "type": "u8" },
                { "name": "inner", "type": { "defined": { "name": "Inner" } } },
                { "name": "big", "type": "u128" },
                { "name": "keys", "type": { "array": ["pubkey", 2] } }
            ] } },
            { "name": "Inner", "serialization": "bytemuck", "repr": { "kind": "c" },
              "type": { "kind": "struct", "fields": [
                { "name": "x", "type": "u16" },
                { "name": "y", "type": "u64" }
            ] } },
            { "name": "Custom", "serialization": "custom",
              "type": { "kind": "struct", "fields": abc } }
        ]
    })
}

/// (0-based byte offset, len) per field, for the report tables.
fn offsets(schema: &Schema) -> Vec<(&str, usize, usize)> {
    schema
        .fields
        .iter()
        .filter_map(|f| {
            let w = f.wire.as_ref()?;
            Some((f.name.as_str(), w.pos? - 1, w.len?))
        })
        .collect()
}

/// `Zc` bytes: a = 7 @ 8, padding 9..16, b = 500 @ 16, c = 9 @ 24, padding 26..32.
fn zc_bytes() -> Vec<u8> {
    let mut b = vec![0u8; 32];
    b[..8].fill(8);
    b[8] = 7;
    b[16..24].copy_from_slice(&500u64.to_le_bytes());
    b[24..26].copy_from_slice(&9u16.to_le_bytes());
    b
}

#[test]
fn bytemuck_offsets_vs_borsh_offsets() {
    let zc = account_spec(&idl(), "Zc").unwrap();
    assert_eq!(zc.serialization, Serialization::Bytemuck);
    assert_eq!(
        offsets(&zc.schema),
        [
            ("discriminator", 0, 8),
            ("a", 8, 1),
            ("b", 16, 8),
            ("c", 24, 2)
        ]
    );
    assert_eq!(zc.schema.width, Some(32));
    assert!(
        zc.layouts.is_empty(),
        "bytemuck is read by the fixed camera only"
    );

    let bc = account_spec(&idl(), "Bc").unwrap();
    assert_eq!(bc.serialization, Serialization::Borsh);
    assert_eq!(
        offsets(&bc.schema),
        [
            ("discriminator", 0, 8),
            ("a", 8, 1),
            ("b", 9, 8),
            ("c", 17, 2)
        ]
    );
    assert_eq!(bc.schema.width, Some(19));
}

#[test]
fn bytemuck_spec_reads_zero_copy_bytes() {
    let zc = account_spec(&idl(), "Zc").unwrap();
    let ctx = observe_account(&zc.schema, &zc.codecs, &zc_bytes());
    assert_eq!(ctx.values["a"], AbsVal::known("7"));
    assert_eq!(ctx.values["b"], AbsVal::known("500"));
    assert_eq!(ctx.values["c"], AbsVal::known("9"));
    let report = eval_schema(&zc.schema, &ctx, None);
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

/// Zero-copy bytes through the Borsh spec: `b` reads 7 padding bytes plus the
/// low byte of the real `b` (500 = f4 01 …) → 0xf4 << 56; `c` reads bytes
/// 17..19 = 01 00 → 1, not 9. Every slot decodes; the values are wrong.
#[test]
fn borsh_spec_misdecodes_bytemuck_bytes() {
    let bc = account_spec(&idl(), "Bc").unwrap();
    let ctx = observe_account(&bc.schema, &bc.codecs, &zc_bytes());
    assert_eq!(ctx.values["a"], AbsVal::known("7"));
    assert_eq!(ctx.values["b"], AbsVal::known((0xf4u64 << 56).to_string()));
    assert_eq!(ctx.values["c"], AbsVal::known("1"));
    assert_ne!(ctx.values["c"], AbsVal::known("9"));
}

/// Nested `#[repr(C)]` struct aligns to its widest field; `u128` aligns to 8
/// (SBF); `[pubkey; 2]` aligns to 1.
#[test]
fn bytemuck_nested_struct_and_u128_alignment() {
    let deep = account_spec(&idl(), "Deep").unwrap();
    assert_eq!(deep.serialization, Serialization::Bytemuck);
    // struct-relative: a 0, inner 8 (x 8, y 16), big 24, keys 40..104 → width 104.
    assert_eq!(
        offsets(&deep.schema),
        [
            ("discriminator", 0, 8),
            ("a", 8, 1),
            ("inner.x", 16, 2),
            ("inner.y", 24, 8),
            ("big", 32, 16),
            ("keys", 48, 64),
        ]
    );
    assert_eq!(deep.schema.width, Some(112));
}

/// `serialization: "custom"`: the program's own layout; only the
/// discriminator is read, every field unobserved.
#[test]
fn custom_serialization_reads_only_the_discriminator() {
    let custom = account_spec(&idl(), "Custom").unwrap();
    assert_eq!(offsets(&custom.schema), [("discriminator", 0, 8)]);
    assert_eq!(custom.schema.width, None);
    assert_eq!(custom.layouts.len(), 1);
}
