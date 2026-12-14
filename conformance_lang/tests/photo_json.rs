//! JSON → photo, in the kernel. One home for the host contract:
//! `{ "values": … }` is an observation, `{ "value": … }` is the value itself,
//! and `unknown` lists the parts that could not be handed over.

#![cfg(feature = "serde")]

use conformance_lang::{
    absent, defined, eval_schema, is, nested, one_of, Field, FindingKind, Invariant, Kind,
    Locator, Others, Partial, Schema, Slot, ValueCtx,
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
    assert!(!seen.is_whole());
    assert_eq!(answers(&s, &seen), (0, 1));
    // whole: `name` is not there, which is Absent; `note` is there, null
    let whole = ValueCtx::from_json(r#"{ "value": { "note": null } }"#).unwrap();
    assert!(whole.is_whole());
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
    assert!(matches!(
        ctx.root.fields.get("report"),
        Some(Slot::Present(Partial::Object(o))) if o.others == Others::Unseen
    ));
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

/// One path, one place: a flat dotted key beside its prefix key is two seats
/// for one name — a seating error, loud, never resolved by precedence. And
/// `#` opens a ghost name, which only a writer's namespace may spell: a
/// message that claims one is mis-wired.
#[test]
fn two_seats_for_one_path_and_spoofed_ghosts_are_seating_errors() {
    for (bad, why) in [
        (
            r#"{ "values": { "pre.amount": "1", "pre": { "amount": "2" } } }"#,
            "flat key beside its prefix record",
        ),
        (
            r#"{ "values": { "a.b": "1", "a.b.c": "2" } }"#,
            "a dotted key under another dotted key",
        ),
        (r##"{ "values": { "#9f3e/amount": "950" } }"##, "a ghost key"),
        (r##"{ "value": { "#x": "1" } }"##, "a ghost key in a whole value"),
        (r##"{ "values": {}, "unknown": ["#x"] }"##, "a ghost unknown path"),
    ] {
        let err = ValueCtx::from_json(bad).expect_err(why);
        assert!(!err.is_empty(), "{why}");
    }
    // Dots inside one flat key alone are still fine (a camera may seat flat).
    let ok = ValueCtx::from_json(r#"{ "values": { "terms.fee_bps": "30" } }"#).unwrap();
    assert!(ok.root.fields.contains_key("terms.fee_bps"));
}
