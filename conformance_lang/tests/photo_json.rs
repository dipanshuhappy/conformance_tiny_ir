//! JSON → photo, in the kernel. One home for the host contract:
//! `{ "values": … }` is an observation, `{ "value": … }` is the value itself,
//! and `unknown` lists the parts that could not be handed over.

#![cfg(feature = "serde")]

use conformance_lang::{
    absent, defined, eval_schema, is, nested, one_of, AbsVal, Field, FindingKind, Invariant, Kind,
    Locator, Schema, ValueCtx,
};

fn field(name: &str, invariants: Vec<Invariant>) -> Field {
    Field {
        name: name.into(),
        locator: Locator::Path(name.into()),
        invariants,
        wire: None,
    }
}

fn schema(fields: Vec<Field>) -> Schema {
    Schema {
        name: "Msg".into(),
        width: None,
        fields,
        rewrites: vec![],
        rest: None,
    }
}

fn answers(schema: &Schema, ctx: &ValueCtx) -> (usize, usize) {
    let report = eval_schema(schema, ctx, None);
    let fails = report.fails().count();
    let open = report
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::Undecidable)
        .count();
    (fails, open)
}

#[test]
fn values_is_an_observation_and_value_is_the_value_itself() {
    let s = schema(vec![field("name", vec![defined()]), field("note", vec![absent()])]);
    // observed: `name` was not looked at; `note: null` says Absent
    let seen = ValueCtx::from_json(r#"{ "values": { "note": null } }"#).unwrap();
    assert!(!seen.whole);
    assert_eq!(answers(&s, &seen), (0, 1));
    // whole: `name` is not there, which is Absent; `note` is there, null
    let whole = ValueCtx::from_json(r#"{ "value": { "note": null } }"#).unwrap();
    assert!(whole.whole);
    assert_eq!(answers(&s, &whole), (2, 0));
}

#[test]
fn null_is_absent_in_an_observation_and_the_value_null_in_a_whole_one() {
    let s = schema(vec![field("note", vec![is(Kind::Null)])]);
    let seen = ValueCtx::from_json(r#"{ "values": { "note": null } }"#).unwrap();
    assert_eq!(answers(&s, &seen).0, 1, "Absent fails `is null`");
    let whole = ValueCtx::from_json(r#"{ "value": { "note": null } }"#).unwrap();
    assert_eq!(answers(&s, &whole), (0, 0), "the value null is a null");
}

#[test]
fn scalars_keep_their_kinds_and_nests_keep_their_shape() {
    let inner = schema(vec![field("code", vec![one_of(&["05"])])]);
    let s = schema(vec![
        field("n", vec![is(Kind::Number)]),
        field("ok", vec![is(Kind::Boolean)]),
        field("report", vec![nested(inner)]),
    ]);
    let ctx =
        ValueCtx::from_json(r#"{ "value": { "n": 5.5, "ok": true, "report": { "code": "99" } } }"#)
            .unwrap();
    let report = eval_schema(&s, &ctx, None);
    let fails: Vec<&str> = report.fails().map(|f| f.field.as_str()).collect();
    assert_eq!(fails, ["report.code"], "{:?}", report.findings);
}

#[test]
fn unknown_rides_outside_the_value_tree() {
    let s = schema(vec![field("eci", vec![defined()])]);
    let ctx = ValueCtx::from_json(r#"{ "values": {}, "unknown": ["eci"] }"#).unwrap();
    assert_eq!(answers(&s, &ctx), (0, 1), "Unknown is not Fail and not a pass");
    // a nested unknown path creates its parent record
    let inner = schema(vec![field("code", vec![one_of(&["05"])])]);
    let s = schema(vec![field("report", vec![nested(inner)])]);
    let ctx = ValueCtx::from_json(r#"{ "values": {}, "unknown": ["report.code"] }"#).unwrap();
    assert_eq!(answers(&s, &ctx), (0, 1));
    assert!(matches!(ctx.values.get("report"), Some(AbsVal::Record(_))));
}

#[test]
fn a_photo_in_the_wrong_shape_is_an_error_never_all_unobserved() {
    for (bad, why) in [
        (r#"{ "eci": "05" }"#, "a stray key"),
        (r#"[1]"#, "not an object"),
        (r#"{ "values": 5 }"#, "values not an object"),
        (r#"{ "value": "x" }"#, "value not an object"),
        (r#"{ "values": {}, "value": {} }"#, "both at once"),
        (r#"{ "values": { "e": "x" }, "unknown": ["e"] }"#, "a path listed twice"),
        (r#"not json"#, "not JSON"),
    ] {
        assert!(ValueCtx::from_json(bad).is_err(), "{why}: {bad}");
    }
}
