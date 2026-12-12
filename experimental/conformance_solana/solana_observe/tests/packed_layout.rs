//! Borsh packed layouts: extents read from the data, seated by one `WireFragment`.

use conformance_lang::{
    eval_schema, nested, one_of, refine, unique, AbsVal, Field, FindingKind, Locator, Schema,
    ValueCtx,
};
use solana_observe::{observe_packed, path_field, Codec, Codecs, Layout};

/// `Vault { owner: Pubkey, count: Option<u64>, names: Vec<String>, flag: bool }`.
fn vault_layout() -> (Vec<(String, Layout)>, Codecs) {
    let layouts = vec![
        ("owner".to_string(), Layout::Fixed(32)),
        ("count".to_string(), Layout::Option(Box::new(Layout::Fixed(8)))),
        ("names".to_string(), Layout::Vec(Box::new(Layout::String))),
        ("flag".to_string(), Layout::Fixed(1)),
    ];
    let codecs = [
        ("owner", Codec::Pubkey),
        ("count", Codec::U64Le),
        ("flag", Codec::Bool),
    ]
    .into_iter()
    .collect();
    (layouts, codecs)
}

fn wire_field(name: &str, invariants: Vec<conformance_lang::Invariant>) -> Field {
    Field {
        name: name.into(),
        locator: Locator::Wire(name.into()),
        invariants,
        wire: None,
    }
}

/// Packed geometry depends on the data: no declared `at` / `width`, no `width`.
fn vault_schema() -> Schema {
    Schema {
        name: "Vault".into(),
        width: None,
        fields: vec![
            wire_field("owner", vec![]),
            wire_field("count", vec![]),
            wire_field("names", vec![unique()]),
            wire_field("flag", vec![one_of(&["true"])]),
        ],
        rewrites: vec![],
        rest: None,
    }
}

fn borsh_string(s: &str) -> Vec<u8> {
    let mut b = (s.len() as u32).to_le_bytes().to_vec();
    b.extend_from_slice(s.as_bytes());
    b
}

fn vault_bytes(count: Option<u64>, names: &[&str], flag: u8) -> Vec<u8> {
    let mut b = vec![0x07u8; 32];
    match count {
        None => b.push(0),
        Some(n) => {
            b.push(1);
            b.extend_from_slice(&n.to_le_bytes());
        }
    }
    b.extend_from_slice(&(names.len() as u32).to_le_bytes());
    for name in names {
        b.extend(borsh_string(name));
    }
    b.push(flag);
    b
}

fn geometry(ctx: &ValueCtx, name: &str) -> (usize, usize) {
    let w = &ctx.wire[name];
    (w.pos.unwrap(), w.len.unwrap())
}

/// The point of the sequential fragment: `count = Some` is 8 bytes wider than
/// `None`, so `flag` sits 8 bytes later. Same layout, two photos.
#[test]
fn option_some_shifts_later_fields_by_payload() {
    let (layouts, codecs) = vault_layout();
    let none = observe_packed(&codecs, &layouts, &vault_bytes(None, &["ab", "xyz"], 1));
    let some = observe_packed(&codecs, &layouts, &vault_bytes(Some(42), &["ab", "xyz"], 1));

    // owner 0..32; count tag at 32; names = 4 + (4+2) + (4+3) = 17 bytes.
    assert_eq!(geometry(&none, "owner"), (1, 32));
    assert_eq!(geometry(&none, "count"), (33, 1));
    assert_eq!(geometry(&none, "names"), (34, 17));
    assert_eq!(geometry(&none, "flag"), (51, 1));

    assert_eq!(geometry(&some, "count"), (33, 9));
    assert_eq!(geometry(&some, "names"), (42, 17));
    assert_eq!(geometry(&some, "flag"), (59, 1));

    assert_eq!(geometry(&some, "flag").0 - geometry(&none, "flag").0, 8);
}

#[test]
fn packed_values_decode() {
    let (layouts, codecs) = vault_layout();
    let none = observe_packed(&codecs, &layouts, &vault_bytes(None, &["ab", "xyz"], 1));
    let some = observe_packed(&codecs, &layouts, &vault_bytes(Some(42), &["ab", "xyz"], 1));
    assert_eq!(
        none.values["owner"],
        AbsVal::known(bs58::encode([0x07u8; 32]).into_string())
    );
    assert_eq!(none.values["count"], AbsVal::Absent);
    assert_eq!(some.values["count"], AbsVal::known("42"));
    for ctx in [&none, &some] {
        assert_eq!(
            ctx.values["names"],
            AbsVal::Array(vec![AbsVal::known("ab"), AbsVal::known("xyz")])
        );
        assert_eq!(ctx.values["flag"], AbsVal::known("true"));
        let report = eval_schema(&vault_schema(), ctx, None);
        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }
}

#[test]
fn packed_flag_false_fails_on_flag() {
    let (layouts, codecs) = vault_layout();
    let ctx = observe_packed(&codecs, &layouts, &vault_bytes(Some(1), &["ab"], 0));
    let report = eval_schema(&vault_schema(), &ctx, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "flag");
    assert!(fails[0].message.contains("oneOf"), "{}", fails[0].message);
}

#[test]
fn packed_duplicate_names_fail_on_names() {
    let (layouts, codecs) = vault_layout();
    let ctx = observe_packed(&codecs, &layouts, &vault_bytes(None, &["ab", "ab"], 1));
    let report = eval_schema(&vault_schema(), &ctx, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "names");
    assert!(fails[0].message.contains("unique"), "{}", fails[0].message);
}

/// Bytes end inside `names` ("xyz" cut after one byte): `names` Absent with no
/// geometry; `flag` unobserved — no value, no geometry, Undecidable not Fail.
#[test]
fn truncated_field_is_absent_and_later_fields_unobserved() {
    let (layouts, codecs) = vault_layout();
    let full = vault_bytes(None, &["ab", "xyz"], 1);
    let cut = &full[..32 + 1 + 4 + 6 + 4 + 1];
    let ctx = observe_packed(&codecs, &layouts, cut);
    assert_eq!(geometry(&ctx, "count"), (33, 1));
    assert_eq!(ctx.values["names"], AbsVal::Absent);
    assert!(!ctx.wire.contains_key("names"));
    assert!(!ctx.values.contains_key("flag"));
    assert!(!ctx.wire.contains_key("flag"));

    let report = eval_schema(&vault_schema(), &ctx, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "names");
    assert!(fails[0].message.contains("absent"), "{}", fails[0].message);
    assert!(report
        .findings
        .iter()
        .any(|f| f.kind == FindingKind::Undecidable && f.field == "flag"));
}

/// Option tag 2: the walk cannot know `count`'s extent → `Unknown`, later
/// fields unobserved. No Fail anywhere.
#[test]
fn unreadable_option_tag_is_unknown_and_stops() {
    let (layouts, codecs) = vault_layout();
    let mut bytes = vault_bytes(None, &["ab"], 1);
    bytes[32] = 2;
    let ctx = observe_packed(&codecs, &layouts, &bytes);
    assert_eq!(ctx.values["count"], AbsVal::Unknown);
    assert!(!ctx.wire.contains_key("count"));
    assert!(!ctx.values.contains_key("names"));
    assert!(!ctx.values.contains_key("flag"));
    let report = eval_schema(&vault_schema(), &ctx, None);
    assert!(report.ok(), "{}", report.fail_summary());
}

#[test]
fn invalid_utf8_string_is_unknown_and_walk_continues() {
    let layouts = vec![
        ("memo".to_string(), Layout::String),
        ("flag".to_string(), Layout::Fixed(1)),
    ];
    let codecs: Codecs = [("flag", Codec::Bool)].into_iter().collect();
    let mut bytes = 2u32.to_le_bytes().to_vec();
    bytes.extend([0xff, 0xfe, 1]);
    let ctx = observe_packed(&codecs, &layouts, &bytes);
    assert_eq!(ctx.values["memo"], AbsVal::Unknown);
    assert_eq!(geometry(&ctx, "memo"), (1, 6));
    assert_eq!(ctx.values["flag"], AbsVal::known("true"));
    assert_eq!(geometry(&ctx, "flag"), (7, 1));
}

/// `cfg: Config { admin: Pubkey, fee_bps: u16 }` → `Fact::Record`, walked by
/// `nested(schema)`; `fee_bps ≤ 10_000` is a refine on the inner field.
fn config_layout() -> (Vec<(String, Layout)>, Codecs, Schema) {
    let layouts = vec![(
        "cfg".to_string(),
        Layout::Struct(vec![
            ("admin".to_string(), Layout::Fixed(32)),
            ("fee_bps".to_string(), Layout::Fixed(2)),
        ]),
    )];
    let codecs = [("cfg.admin", Codec::Pubkey), ("cfg.fee_bps", Codec::U16Le)]
        .into_iter()
        .collect();
    let config = Schema {
        name: "Config".into(),
        width: None,
        fields: vec![path_field(
            "fee_bps",
            vec![refine(|s| s.parse::<u16>().is_ok_and(|n| n <= 10_000)).into()],
        )],
        rewrites: vec![],
        rest: None,
    };
    let schema = Schema {
        name: "Pool".into(),
        width: None,
        fields: vec![wire_field("cfg", vec![nested(config)])],
        rewrites: vec![],
        rest: None,
    };
    (layouts, codecs, schema)
}

fn config_bytes(fee_bps: u16) -> Vec<u8> {
    let mut b = vec![0x09u8; 32];
    b.extend_from_slice(&fee_bps.to_le_bytes());
    b
}

#[test]
fn nested_struct_is_a_record() {
    let (layouts, codecs, schema) = config_layout();
    let ctx = observe_packed(&codecs, &layouts, &config_bytes(30));
    let AbsVal::Record(cfg) = &ctx.values["cfg"] else {
        panic!("{:?}", ctx.values["cfg"]);
    };
    assert_eq!(cfg["fee_bps"], AbsVal::known("30"));
    assert_eq!(geometry(&ctx, "cfg"), (1, 34));
    let report = eval_schema(&schema, &ctx, None);
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

#[test]
fn nested_struct_fee_over_max_fails_on_cfg_fee_bps() {
    let (layouts, codecs, schema) = config_layout();
    let ctx = observe_packed(&codecs, &layouts, &config_bytes(20_000));
    let report = eval_schema(&schema, &ctx, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "cfg.fee_bps");
}

fn kind_layout() -> Vec<(String, Layout)> {
    vec![
        (
            "kind".to_string(),
            Layout::Enum(vec![
                ("Open".to_string(), Layout::Struct(vec![])),
                ("Closed".to_string(), Layout::Struct(vec![])),
                (
                    "Limit".to_string(),
                    Layout::Struct(vec![("max".to_string(), Layout::Fixed(8))]),
                ),
            ]),
        ),
        ("flag".to_string(), Layout::Fixed(1)),
    ]
}

fn kind_codecs() -> Codecs {
    [("kind.Limit.max", Codec::U64Le), ("flag", Codec::Bool)]
        .into_iter()
        .collect()
}

/// Unit variants are their index, so `one_of` of indices is the enum's region.
#[test]
fn unit_enum_variant_index_one_of() {
    let schema = Schema {
        name: "Gate".into(),
        width: None,
        fields: vec![wire_field("kind", vec![one_of(&["0"])])],
        rewrites: vec![],
        rest: None,
    };
    let open = observe_packed(&kind_codecs(), &kind_layout(), &[0, 1]);
    assert_eq!(open.values["kind"], AbsVal::known("0"));
    assert_eq!(geometry(&open, "flag"), (2, 1));
    assert!(eval_schema(&schema, &open, None).findings.is_empty());

    let closed = observe_packed(&kind_codecs(), &kind_layout(), &[1, 1]);
    let report = eval_schema(&schema, &closed, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "kind");
}

#[test]
fn data_enum_variant_is_record_and_shifts() {
    let mut bytes = vec![2];
    bytes.extend_from_slice(&500u64.to_le_bytes());
    bytes.push(1);
    let ctx = observe_packed(&kind_codecs(), &kind_layout(), &bytes);
    assert_eq!(
        ctx.values["kind"],
        AbsVal::Record(
            [
                ("variant".to_string(), AbsVal::known("2")),
                ("max".to_string(), AbsVal::known("500")),
            ]
            .into_iter()
            .collect()
        )
    );
    assert_eq!(geometry(&ctx, "kind"), (1, 9));
    assert_eq!(geometry(&ctx, "flag"), (10, 1));
}

#[test]
fn enum_index_out_of_range_is_unknown_and_stops() {
    let ctx = observe_packed(&kind_codecs(), &kind_layout(), &[5, 1]);
    assert_eq!(ctx.values["kind"], AbsVal::Unknown);
    assert!(!ctx.values.contains_key("flag"));
}

#[test]
fn fixed_array_of_elements() {
    let layouts = vec![(
        "levels".to_string(),
        Layout::Array(Box::new(Layout::Fixed(2)), 3),
    )];
    let codecs: Codecs = [("levels", Codec::U16Le)].into_iter().collect();
    let ctx = observe_packed(&codecs, &layouts, &[1, 0, 2, 0, 3, 0]);
    assert_eq!(
        ctx.values["levels"],
        AbsVal::Array(vec![AbsVal::known("1"), AbsVal::known("2"), AbsVal::known("3")])
    );
    assert_eq!(geometry(&ctx, "levels"), (1, 6));
}
