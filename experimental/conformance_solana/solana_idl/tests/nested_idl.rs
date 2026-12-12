//! B2: nested `defined` structs.
//!
//! Fixed struct in the fixed prefix → flat leaves (`cfg.mode`) with declared
//! geometry for the fixed camera, plus `cfg` itself carrying
//! `nested(Config)` (no geometry: it would overlap its leaves) for the
//! packed camera's `Fact::Record`. A struct of data-dependent width is a
//! `Layout::Struct` only.
//!
//! Naming: a plain `nested` reports the inner field under the full path
//! (`cfg.mode`), so both cameras name the same Fail. Each camera leaves the
//! other's keys unobserved → Undecidable, never Fail.

use std::collections::BTreeSet;

use conformance_lang::{eval_schema, CheckReport, FindingKind, Schema};
use serde_json::{json, Value};
use solana_idl::account_spec;
use solana_observe::{observe_account, observe_packed, Codec, Layout};

/// Legacy string form `{"defined": "Config"}` and new form side by side.
fn idl() -> Value {
    json!({
        "address": "Nest111111111111111111111111111111111111111",
        "metadata": { "name": "nest", "version": "0.1.0", "spec": "0.1.0" },
        "accounts": [
            { "name": "Pool", "discriminator": [3, 3, 3, 3, 3, 3, 3, 3] },
            { "name": "Wrapper", "discriminator": [4, 4, 4, 4, 4, 4, 4, 4] }
        ],
        "types": [
            { "name": "Pool", "type": { "kind": "struct", "fields": [
                { "name": "cfg", "type": { "defined": { "name": "Config" } } },
                { "name": "tail", "type": "u8" }
            ] } },
            { "name": "Config", "type": { "kind": "struct", "fields": [
                { "name": "admin", "type": "pubkey" },
                { "name": "mode", "type": { "defined": "Mode" } },
                { "name": "fee_bps", "type": "u16" }
            ] } },
            { "name": "Mode", "type": { "kind": "enum", "variants": [
                { "name": "Open" }, { "name": "Closed" }
            ] } },
            { "name": "Wrapper", "type": { "kind": "struct", "fields": [
                { "name": "inner", "type": { "defined": { "name": "Inner" } } },
                { "name": "tail", "type": "u8" }
            ] } },
            { "name": "Inner", "type": { "kind": "struct", "fields": [
                { "name": "label", "type": "string" },
                { "name": "mode", "type": { "defined": { "name": "Mode" } } }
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

fn undecidable(report: &CheckReport) -> BTreeSet<&str> {
    report
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::Undecidable)
        .map(|f| f.field.as_str())
        .collect()
}

fn pool_bytes(mode: u8) -> Vec<u8> {
    let mut b = vec![3u8; 8];
    b.extend_from_slice(&[9u8; 32]);
    b.push(mode);
    b.extend_from_slice(&30u16.to_le_bytes());
    b.push(1);
    b
}

#[test]
fn fixed_nested_struct_is_flat_leaves_and_a_struct_layout() {
    let spec = account_spec(&idl(), "Pool").unwrap();
    let names: Vec<_> = spec.schema.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "discriminator",
            "cfg",
            "cfg.admin",
            "cfg.mode",
            "cfg.fee_bps",
            "tail"
        ]
    );
    assert_eq!(geometry(&spec.schema, "cfg"), None);
    assert_eq!(geometry(&spec.schema, "cfg.admin"), Some((9, 32)));
    assert_eq!(geometry(&spec.schema, "cfg.mode"), Some((41, 1)));
    assert_eq!(geometry(&spec.schema, "cfg.fee_bps"), Some((42, 2)));
    assert_eq!(geometry(&spec.schema, "tail"), Some((44, 1)));
    assert_eq!(spec.schema.width, Some(44));
    assert_eq!(spec.codecs.0["cfg.admin"], Codec::Pubkey);
    assert_eq!(spec.codecs.0["cfg.mode"], Codec::Enum);
    assert_eq!(spec.codecs.0["cfg.fee_bps"], Codec::U16Le);
    assert_eq!(
        spec.layouts[1],
        (
            "cfg".to_string(),
            Layout::Struct(vec![
                ("admin".to_string(), Layout::Fixed(32)),
                ("mode".to_string(), Layout::Fixed(1)),
                ("fee_bps".to_string(), Layout::Fixed(2)),
            ])
        )
    );
    let cfg = spec.schema.fields.iter().find(|f| f.name == "cfg").unwrap();
    assert!(format!("{:?}", cfg.invariants).starts_with("[Nested(Schema { name: \"Config\""));
}

#[test]
fn nested_struct_passes_in_both_cameras() {
    let spec = account_spec(&idl(), "Pool").unwrap();
    let fixed = eval_schema(
        &spec.schema,
        &observe_account(&spec.schema, &spec.codecs, &pool_bytes(1)),
        None,
    );
    assert!(fixed.ok(), "{}", fixed.fail_summary());
    assert_eq!(undecidable(&fixed), BTreeSet::from(["cfg"]));

    let packed = eval_schema(
        &spec.schema,
        &observe_packed(&spec.codecs, &spec.layouts, &pool_bytes(1)),
        None,
    );
    assert!(packed.ok(), "{}", packed.fail_summary());
    assert_eq!(
        undecidable(&packed),
        BTreeSet::from(["cfg.admin", "cfg.mode", "cfg.fee_bps"])
    );
}

/// `Config.mode` byte 2 (Mode has 2 variants): every Fail is on `cfg.mode`,
/// for the oneOf reason, in each camera. The schema states the rule from two
/// seats — the flat leaf (fixed camera) and the `nested(Config)` walk — and
/// since all readers resolve alike, the packed photo is seen from both:
/// one place, stated twice, failed twice, never in disagreement.
#[test]
fn nested_enum_out_of_range_fails_on_cfg_mode() {
    let spec = account_spec(&idl(), "Pool").unwrap();
    for (camera, ctx, stated) in [
        (
            "fixed",
            observe_account(&spec.schema, &spec.codecs, &pool_bytes(2)),
            1,
        ),
        (
            "packed",
            observe_packed(&spec.codecs, &spec.layouts, &pool_bytes(2)),
            2,
        ),
    ] {
        let report = eval_schema(&spec.schema, &ctx, None);
        let fails: Vec<_> = report.fails().collect();
        assert_eq!(fails.len(), stated, "{camera}: {}", report.fail_summary());
        for fail in fails {
            assert_eq!(fail.field, "cfg.mode", "{camera}");
            assert!(fail.message.contains("oneOf"), "{camera}: {}", fail.message);
        }
    }
}

/// `Inner { label: String, mode }`: no flat leaves, `Layout::Struct` only;
/// the fixed camera leaves `inner` (and `tail`) unobserved.
#[test]
fn variable_nested_struct_is_layout_only() {
    let spec = account_spec(&idl(), "Wrapper").unwrap();
    let names: Vec<_> = spec.schema.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["discriminator", "inner", "tail"]);
    assert_eq!(spec.schema.width, None);
    assert_eq!(geometry(&spec.schema, "inner"), None);
    assert_eq!(
        spec.layouts[1],
        (
            "inner".to_string(),
            Layout::Struct(vec![
                ("label".to_string(), Layout::String),
                ("mode".to_string(), Layout::Fixed(1)),
            ])
        )
    );

    let bytes = |mode: u8| {
        let mut b = vec![4u8; 8];
        b.extend_from_slice(&2u32.to_le_bytes());
        b.extend_from_slice(b"hi");
        b.push(mode);
        b.push(7);
        b
    };
    let ok = eval_schema(
        &spec.schema,
        &observe_packed(&spec.codecs, &spec.layouts, &bytes(0)),
        None,
    );
    assert!(ok.findings.is_empty(), "{:?}", ok.findings);

    let bad = eval_schema(
        &spec.schema,
        &observe_packed(&spec.codecs, &spec.layouts, &bytes(2)),
        None,
    );
    let fails: Vec<_> = bad.fails().collect();
    assert_eq!(fails.len(), 1, "{}", bad.fail_summary());
    assert_eq!(fails[0].field, "inner.mode");

    let fixed = eval_schema(
        &spec.schema,
        &observe_account(&spec.schema, &spec.codecs, &bytes(2)),
        None,
    );
    assert!(fixed.ok(), "{}", fixed.fail_summary());
    assert_eq!(undecidable(&fixed), BTreeSet::from(["inner"]));
}
