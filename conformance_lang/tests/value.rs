//! The photo holds real values: a scalar has a kind, and a record can be seen
//! whole. One message runs through every test: `{ kind, name, max }`.

use conformance_lang::{
    absent, defined, each, each_from, eq_field, eval_schema, ge_field, is, item, le_field,
    length, lt_field, multiple_of, nested, one_of, one_of_atoms, or_absent, pred_eq, range,
    refine, refine_on, refine_score, shape, undecidable, unique, when, AbsVal, Atom, Field,
    FindingKind, Form, Invariant, Kind, Locator, Range, Rule, Schema, Value, ValueCtx,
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
        rest: None,
        rewrites: vec![],
    }
}

/// `(fails, undecidables)` — the two are never added together.
fn score(schema: &Schema, ctx: &ValueCtx) -> (Vec<String>, Vec<String>) {
    let report = eval_schema(schema, ctx, None);
    let of = |kind: FindingKind| {
        report
            .findings
            .iter()
            .filter(|f| f.kind == kind)
            .map(|f| format!("{}: {}", f.field, f.message))
            .collect::<Vec<_>>()
    };
    (of(FindingKind::Fail), of(FindingKind::Undecidable))
}

fn msg(members: &[(&str, AbsVal)]) -> std::collections::BTreeMap<String, AbsVal> {
    members
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

#[test]
fn a_number_is_not_the_string_that_spells_it() {
    let s = schema(vec![field("max", vec![one_of(&["5"])])]);
    let (fails, und) = score(&s, &ValueCtx::default().lit("max", "5"));
    assert!(fails.is_empty() && und.is_empty());
    let (fails, _) = score(&s, &ValueCtx::default().seen("max", AbsVal::num(5.0)));
    assert!(fails[0].contains("= 5 not in"), "{fails:?}");

    // A string refine is about strings. `5` is Known, and Known-illegal.
    let s = schema(vec![field("max", vec![refine(|_| true).into()])]);
    let (fails, _) = score(&s, &ValueCtx::default().seen("max", AbsVal::num(5.0)));
    assert!(fails[0].contains("not a string"), "{fails:?}");
}

#[test]
fn a_typed_refine_reads_a_number_and_each_number_of_a_list() {
    let at_least_5 = || -> Invariant { refine_on::<f64>(|n| *n >= 5.0).into() };
    let s = schema(vec![field("max", vec![at_least_5()])]);
    let run = |v: AbsVal| score(&s, &ValueCtx::default().seen("max", v));

    assert_eq!(run(AbsVal::num(7.0)), (vec![], vec![]));
    let (fails, _) = run(AbsVal::num(3.0));
    assert!(fails[0].contains("= 3"), "{fails:?}");
    let (fails, _) = run(AbsVal::known("7"));
    assert!(fails[0].contains("not a number"), "{fails:?}");

    let (fails, und) = run(AbsVal::Unknown);
    assert!(fails.is_empty() && und.len() == 1, "Unknown is not Fail");

    // One Known-illegal item is a Fail even beside an Unknown one.
    let (fails, _) = run(AbsVal::Array(vec![AbsVal::Unknown, AbsVal::num(1.0)]));
    assert!(fails[0].contains("= 1"), "{fails:?}");
    let (fails, und) = run(AbsVal::Array(vec![AbsVal::num(9.0), AbsVal::Unknown]));
    assert!(fails.is_empty() && und.len() == 1);
}

#[test]
fn unique_counts_numbers_too() {
    let s = schema(vec![field("xs", vec![unique()])]);
    let run = |xs: Vec<AbsVal>| score(&s, &ValueCtx::default().array_of("xs", xs));
    let (fails, _) = run(vec![AbsVal::num(1.0), AbsVal::num(1.0)]);
    assert!(fails[0].contains("duplicates 1"), "{fails:?}");
    // 1 and "1" are two values.
    assert_eq!(run(vec![AbsVal::num(1.0), AbsVal::known("1")]), (vec![], vec![]));
}

#[test]
fn shape_record_is_a_record_and_nothing_else() {
    let s = schema(vec![field("msg", vec![shape(Form::Record)])]);
    let run = |v: AbsVal| score(&s, &ValueCtx::default().seen("msg", v));
    assert_eq!(run(AbsVal::Record(msg(&[]))), (vec![], vec![]));
    assert_eq!(run(AbsVal::Whole(msg(&[]))), (vec![], vec![]));
    for not_a_record in [AbsVal::known("hi"), AbsVal::Array(vec![AbsVal::Whole(msg(&[]))])] {
        let (fails, _) = run(not_a_record);
        assert!(fails[0].contains("not a record"), "{fails:?}");
    }
}

/// The same record, seen two ways. Observed: `name` was not looked at, so it
/// is Undecidable. Whole: there is nothing left to look at, so it is Absent.
#[test]
fn a_missing_name_is_unobserved_in_a_record_and_absent_in_a_whole_one() {
    let inner = schema(vec![
        field("kind", vec![one_of(&["hi", "bye"])]),
        field("name", vec![defined()]),
    ]);
    let s = schema(vec![field("msg", vec![nested(inner.clone())])]);
    let only_kind = msg(&[("kind", AbsVal::known("hi"))]);

    let (fails, und) = score(&s, &ValueCtx::default().seen("msg", AbsVal::Record(only_kind.clone())));
    assert!(fails.is_empty(), "unobserved is not Absent: {fails:?}");
    assert!(und[0].starts_with("msg.name"), "{und:?}");

    let (fails, und) = score(&s, &ValueCtx::default().seen("msg", AbsVal::Whole(only_kind.clone())));
    assert!(fails[0].starts_with("msg.name") && fails[0].contains("absent"), "{fails:?}");
    assert!(und.is_empty());

    // The top of the photo follows the same law.
    let mut top = ValueCtx::default().lit("kind", "hi");
    assert!(score(&inner, &top).0.is_empty());
    top.whole = true;
    assert!(score(&inner, &top).0[0].contains("absent"));
}

/// A rule over the whole message: the name must fit in `max`. One string and
/// one number, read together.
fn name_fits() -> Invariant {
    refine_on::<Value>(|m| {
        let name = m.get("name").and_then(Value::as_str);
        let max = m.get("max").and_then(Value::as_num);
        matches!((name, max), (Some(name), Some(max)) if name.chars().count() as f64 <= max)
    })
    .into()
}

#[test]
fn a_whole_value_refine_reads_the_record_at_once() {
    let s = schema(vec![field("msg", vec![name_fits()])]);
    let run = |v: AbsVal| score(&s, &ValueCtx::default().seen("msg", v));
    let ada = |max: f64| msg(&[("name", AbsVal::known("Ada")), ("max", AbsVal::num(max))]);

    assert_eq!(run(AbsVal::Whole(ada(3.0))), (vec![], vec![]));
    let (fails, _) = run(AbsVal::Whole(ada(2.0)));
    assert!(fails[0].contains(r#""name": "Ada""#) && fails[0].contains(r#""max": 2"#), "{fails:?}");
}

/// Known-illegal only. Each photo below *looks* like a name that does not fit,
/// but none of them is a whole Known value — so none of them may Fail.
#[test]
fn a_whole_value_refine_never_fails_a_photo_with_a_hole() {
    let s = schema(vec![field("msg", vec![name_fits()])]);
    let run = |v: AbsVal| score(&s, &ValueCtx::default().seen("msg", v));
    let too_long = [("name", AbsVal::known("Ada")), ("max", AbsVal::num(2.0))];

    // Observed, not whole: some other part of the record may not have been seen.
    let (fails, und) = run(AbsVal::Record(msg(&too_long)));
    assert!(fails.is_empty() && und[0].contains("not observed whole"), "{fails:?} {und:?}");

    // Whole, but one member is Unknown.
    let holed = msg(&[("name", AbsVal::Unknown), ("max", AbsVal::num(2.0))]);
    let (fails, und) = run(AbsVal::Whole(holed));
    assert!(fails.is_empty() && und.len() == 1, "{fails:?} {und:?}");

    let (fails, und) = run(AbsVal::Unknown);
    assert!(fails.is_empty() && und.len() == 1);

    // Absent is a fact, and the rule is about a message that is there.
    let (fails, _) = run(AbsVal::Absent);
    assert!(fails[0].contains("is absent"), "{fails:?}");
}

#[test]
fn an_absent_member_is_left_out_of_the_value_and_null_is_kept() {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let sink = seen.clone();
    let spy: Invariant = refine_on::<Value>(move |v| {
        *sink.lock().unwrap() = Some(v.clone());
        true
    })
    .into();
    let s = schema(vec![field("msg", vec![spy])]);
    let photo = AbsVal::Whole(msg(&[
        ("kind", AbsVal::known("bye")),
        ("name", AbsVal::Absent),
        ("note", AbsVal::Known(Atom::Null)),
        ("tags", AbsVal::Array(vec![AbsVal::bool(true)])),
    ]));
    assert_eq!(score(&s, &ValueCtx::default().seen("msg", photo)), (vec![], vec![]));
    let got = seen.lock().unwrap().clone().expect("the refine ran");
    assert_eq!(format!("{got:?}"), r#"{"kind": "bye", "note": null, "tags": [true]}"#);
}

// ---- data words: a rule that is data, built into a refine like `matches`

/// The answer for one rule on one photo of `x`: `(fails, cannot tell)`.
fn on(rule: Invariant, photo: AbsVal) -> (usize, usize) {
    let s = schema(vec![field("x", vec![rule])]);
    let (fails, open) = score(&s, &ValueCtx::default().seen("x", photo));
    (fails.len(), open.len())
}

const PASS: (usize, usize) = (0, 0);
const FAIL: (usize, usize) = (1, 0);
const CANNOT_TELL: (usize, usize) = (0, 1);

fn list(items: &[AbsVal]) -> AbsVal {
    AbsVal::Array(items.to_vec())
}

#[test]
fn is_reads_the_kind_of_one_scalar() {
    let null = AbsVal::Known(Atom::Null);
    for (kind, yes, no) in [
        (Kind::String, AbsVal::known("5"), AbsVal::num(5.0)),
        (Kind::Number, AbsVal::num(5.5), AbsVal::known("5")),
        (Kind::Boolean, AbsVal::bool(false), AbsVal::num(0.0)),
        (Kind::Null, null.clone(), AbsVal::known("")),
        (Kind::Integer, AbsVal::num(5.0), AbsVal::num(5.5)),
    ] {
        assert_eq!(on(is(kind), yes.clone()), PASS, "{kind:?} {yes:?}");
        assert_eq!(on(is(kind), no.clone()), FAIL, "{kind:?} {no:?}");
        // One scalar, exactly: a list of them is not one.
        assert_eq!(on(is(kind), list(&[yes])), FAIL, "{kind:?} in a list");
        assert_eq!(on(is(kind), AbsVal::Whole(msg(&[]))), FAIL);
        assert_eq!(on(is(kind), AbsVal::Absent), FAIL);
        // It is there, but which kind is not known.
        assert_eq!(on(is(kind), AbsVal::Unknown), CANNOT_TELL);
    }
    // an integer is one a JS number holds exactly
    assert_eq!(on(is(Kind::Integer), AbsVal::num(9007199254740991.0)), PASS);
    assert_eq!(on(is(Kind::Integer), AbsVal::num(9007199254740992.0)), FAIL);
    assert_eq!(on(is(Kind::Integer), AbsVal::num(-3.0)), PASS);
}

#[test]
fn one_of_atoms_holds_any_scalar_and_keeps_kinds_apart() {
    let rule = || one_of_atoms(vec![Atom::Num(5.0), "a".into(), Atom::Bool(true), Atom::Null]);
    for legal in [AbsVal::num(5.0), AbsVal::known("a"), AbsVal::bool(true), AbsVal::Known(Atom::Null)] {
        assert_eq!(on(rule(), legal), PASS);
    }
    for illegal in [AbsVal::known("5"), AbsVal::num(6.0), AbsVal::bool(false), AbsVal::known("true")] {
        assert_eq!(on(rule(), illegal), FAIL);
    }
    assert_eq!(on(rule(), AbsVal::Unknown), CANNOT_TELL);
    assert_eq!(on(rule(), list(&[AbsVal::num(5.0)])), FAIL);
}

#[test]
fn range_reads_each_bound_as_written() {
    let between = |r: Range, n: f64| on(range(r), AbsVal::num(n));
    let ge18 = || Range { ge: Some(18.0), ..Range::default() };
    assert_eq!(between(ge18(), 18.0), PASS);
    assert_eq!(between(ge18(), 17.999), FAIL);
    let gt18 = || Range { gt: Some(18.0), ..Range::default() };
    assert_eq!(between(gt18(), 18.0), FAIL, "exclusive");
    assert_eq!(between(gt18(), 18.001), PASS);
    let window = || Range { ge: Some(0.0), lt: Some(10.0), ..Range::default() };
    assert_eq!(between(window(), 0.0), PASS);
    assert_eq!(between(window(), 10.0), FAIL);
    assert_eq!(between(window(), -0.5), FAIL);
    let le = || Range { le: Some(3.0), ..Range::default() };
    assert_eq!(between(le(), 3.0), PASS);
    assert_eq!(between(le(), 3.5), FAIL);
    // a range is about a number
    assert_eq!(on(range(ge18()), AbsVal::known("20")), FAIL);
    assert_eq!(on(range(ge18()), AbsVal::Unknown), CANNOT_TELL);
}

#[test]
fn multiple_of_is_whole_steps() {
    for (n, legal) in [(10.0, true), (0.0, true), (-15.0, true), (7.0, false), (2.5, false)] {
        let want = if legal { PASS } else { FAIL };
        assert_eq!(on(multiple_of(5.0).unwrap(), AbsVal::num(n)), want, "{n}");
    }
    // A step that is not a whole number is not this rule: 0.3 / 0.1 is not 3 in
    // floating point, and a rule that guesses is refused when it is written.
    assert!(multiple_of(0.1).is_err());
    assert!(multiple_of(0.0).is_err());
}

#[test]
fn length_counts_code_points_of_a_string_and_items_of_a_list() {
    let exactly = |n: usize| length(Some(n), Some(n));
    assert_eq!(on(exactly(2), AbsVal::known("ab")), PASS);
    // one code point, though it is two UTF-16 units and four bytes
    assert_eq!(on(exactly(1), AbsVal::known("😀")), PASS);
    // two code points, though it is one thing on the screen
    assert_eq!(on(exactly(2), AbsVal::known("e\u{301}")), PASS);
    assert_eq!(on(length(Some(3), None), AbsVal::known("ab")), FAIL);
    assert_eq!(on(length(None, Some(1)), AbsVal::known("ab")), FAIL);

    let two = list(&[AbsVal::num(1.0), AbsVal::Unknown]);
    assert_eq!(on(exactly(2), two.clone()), PASS, "how many items there are is known, whatever they are");
    assert_eq!(on(length(Some(3), None), two), FAIL);
    // a number has no length, and neither has a field that is not there —
    // not even "at most 5": absent is not the empty string
    assert_eq!(on(exactly(1), AbsVal::num(5.0)), FAIL);
    assert_eq!(on(length(None, Some(5)), AbsVal::Absent), FAIL);
    assert_eq!(on(length(None, Some(5)), AbsVal::Whole(msg(&[]))), FAIL);
    assert_eq!(on(exactly(1), AbsVal::Unknown), CANNOT_TELL);
}

// ---- each: every item of a list, as its own slot

#[test]
fn each_scores_every_item_as_one_slot() {
    let strings = || each(is(Kind::String));
    assert_eq!(on(strings(), list(&[AbsVal::known("a"), AbsVal::known("b")])), PASS);
    assert_eq!(on(strings(), list(&[])), PASS);
    assert_eq!(on(strings(), list(&[AbsVal::known("a"), AbsVal::num(1.0)])), FAIL);
    // An item is one value: a list inside the list is not a string.
    assert_eq!(on(strings(), list(&[list(&[AbsVal::known("a")])])), FAIL);
    // A Known-illegal item is a Fail even beside an Unknown one.
    assert_eq!(on(strings(), list(&[AbsVal::Unknown, AbsVal::num(1.0)])), FAIL);
    assert_eq!(on(strings(), list(&[AbsVal::known("a"), AbsVal::Unknown])), CANNOT_TELL);
    // `each` is about a list
    assert_eq!(on(strings(), AbsVal::known("a")), FAIL);
    assert_eq!(on(strings(), AbsVal::Absent), FAIL);
    assert_eq!(on(strings(), AbsVal::Unknown), CANNOT_TELL);
}

#[test]
fn each_names_the_item_and_can_read_the_fields_beside_the_list() {
    // tags: each is a|b — but when kind is hi, each must be a.
    let rule = each(Invariant::All(vec![one_of(&["a", "b"]), when(pred_eq("kind", "hi"), one_of(&["a"]))]));
    let s = schema(vec![field("tags", vec![rule])]);
    let tags = list(&[AbsVal::known("a"), AbsVal::known("b"), AbsVal::known("z")]);

    let (fails, _) = score(&s, &ValueCtx::default().lit("kind", "bye").seen("tags", tags.clone()));
    assert_eq!(fails.len(), 1);
    assert!(fails[0].contains("`tags[2]`"), "the message names the item: {fails:?}");

    let (fails, _) = score(&s, &ValueCtx::default().lit("kind", "hi").seen("tags", tags));
    assert!(fails[0].contains("`tags[1]`"), "b is illegal for a hi, and it comes first: {fails:?}");
}

/// Without `each`, `nested` walks records inside a list *and inside the lists
/// in it*. With `each(shape(record))` an item is exactly one record.
#[test]
fn each_makes_a_list_of_records_exact() {
    let inner = schema(vec![field("kind", vec![one_of(&["hi", "bye"])])]);
    let rules = || vec![each(shape(Form::Record)), nested(inner.clone())];
    let hi = AbsVal::Whole(msg(&[("kind", AbsVal::known("hi"))]));
    let s = schema(vec![field("msgs", rules())]);
    let run = |v: AbsVal| score(&s, &ValueCtx::default().seen("msgs", v));

    assert_eq!(run(list(&[hi.clone(), hi.clone()])), (vec![], vec![]));
    let (fails, _) = run(list(&[list(std::slice::from_ref(&hi))]));
    assert!(fails[0].contains("`msgs[0]` is not a record"), "{fails:?}");
    // and the walk still names the member that is wrong
    let nope = AbsVal::Whole(msg(&[("kind", AbsVal::known("nope"))]));
    let (fails, _) = run(list(&[hi, nope]));
    assert!(fails[0].starts_with("msgs[1].kind"), "{fails:?}");
}

// ---- item: one place in a list

#[test]
fn item_scores_one_place_and_a_place_past_the_end_is_absent() {
    // ["INR", 100]: a string, then a number.
    let price = || Invariant::All(vec![item(0, is(Kind::String)), item(1, is(Kind::Number))]);
    assert_eq!(on(price(), list(&[AbsVal::known("INR"), AbsVal::num(100.0)])), PASS);
    assert_eq!(on(price(), list(&[AbsVal::num(100.0), AbsVal::known("INR")])), FAIL);
    // too short: place 1 is not there, and a number that is not there is not a number
    assert_eq!(on(price(), list(&[AbsVal::known("INR")])), FAIL);
    // …unless the rule for that place allows it to be missing
    let open_ended = || Invariant::All(vec![item(0, is(Kind::String)), item(1, or_absent(is(Kind::Number)))]);
    assert_eq!(on(open_ended(), list(&[AbsVal::known("INR")])), PASS);
    assert_eq!(on(open_ended(), list(&[AbsVal::known("INR"), AbsVal::known("x")])), FAIL);
    // a place that is there and not read
    assert_eq!(on(price(), list(&[AbsVal::known("INR"), AbsVal::Unknown])), CANNOT_TELL);
    // one Known-illegal place is a Fail, whatever the other is
    assert_eq!(on(price(), list(&[AbsVal::num(1.0), AbsVal::Unknown])), FAIL);
    // `item` is about a list
    assert_eq!(on(price(), AbsVal::known("INR")), FAIL);
    assert_eq!(on(price(), AbsVal::Unknown), CANNOT_TELL);
}

#[test]
fn item_names_the_place_in_its_message() {
    let s = schema(vec![field("price", vec![item(0, is(Kind::String)), item(1, is(Kind::Number))])]);
    let (fails, _) = score(&s, &ValueCtx::default().seen("price", list(&[AbsVal::num(100.0), AbsVal::known("INR")])));
    assert!(fails[0].contains("`price[0]` = 100, not String"), "{fails:?}");
    assert!(fails[1].contains("`price[1]` = \"INR\", not Number"), "{fails:?}");
}

// ---- any: when nothing fits, say why for each option

#[test]
fn any_that_fits_no_option_says_why_for_each() {
    let contact = Invariant::Any(vec![is(Kind::String), is(Kind::Number)]);
    let s = schema(vec![field("contact", vec![contact])]);
    let (fails, _) = score(&s, &ValueCtx::default().seen("contact", AbsVal::bool(true)));
    assert_eq!(fails.len(), 1);
    assert!(fails[0].contains("fits none of 2 options"), "{fails:?}");
    assert!(fails[0].contains("not String") && fails[0].contains("not Number"), "{fails:?}");

    // `or_absent` is "the rule, or not there". For a value that is there, the
    // only thing to say is what the rule says.
    let s = schema(vec![field("contact", vec![or_absent(one_of(&["hi"]))])]);
    let (fails, _) = score(&s, &ValueCtx::default().lit("contact", "nope"));
    assert!(fails[0].contains("not in [\"hi\"]") && !fails[0].contains("options"), "{fails:?}");
}

// ---- rest: the names a Schema does not list

fn closed(rest: Vec<Invariant>) -> Schema {
    Schema {
        rest: Some(rest),
        ..schema(vec![field("name", vec![is(Kind::String)])])
    }
}

fn whole_of(members: &[(&str, AbsVal)]) -> ValueCtx {
    ValueCtx {
        values: msg(members),
        whole: true,
        ..ValueCtx::default()
    }
}

fn seen_of(members: &[(&str, AbsVal)]) -> ValueCtx {
    ValueCtx {
        values: msg(members),
        ..ValueCtx::default()
    }
}

/// `rest: absent` — no name but the ones listed.
#[test]
fn rest_is_the_rule_for_every_name_the_schema_does_not_list() {
    let strict = closed(vec![absent()]);
    let ada = ("name", AbsVal::known("Ada"));
    let age = ("age", AbsVal::num(5.0));

    assert_eq!(score(&strict, &whole_of(std::slice::from_ref(&ada))), (vec![], vec![]));
    let (fails, open) = score(&strict, &whole_of(&[ada.clone(), age.clone()]));
    assert!(fails.len() == 1 && fails[0].starts_with("age") && fails[0].contains("is present"), "{fails:?}");
    assert!(open.is_empty());

    // A record of numbers: no listed names, and every name holds a number.
    let scores = Schema { rest: Some(vec![is(Kind::Number)]), ..schema(vec![]) };
    assert_eq!(score(&scores, &whole_of(&[("maths", AbsVal::num(90.0)), ("physics", AbsVal::num(80.0))])), (vec![], vec![]));
    assert_eq!(score(&scores, &whole_of(&[])), (vec![], vec![]));
    let (fails, _) = score(&scores, &whole_of(&[("maths", AbsVal::known("ninety"))]));
    assert!(fails[0].starts_with("maths") && fails[0].contains("not Number"), "{fails:?}");

    // With no `rest`, other names are nobody's business.
    let loose = schema(vec![field("name", vec![is(Kind::String)])]);
    assert_eq!(score(&loose, &whole_of(&[ada, age])), (vec![], vec![]));
}

/// A photo that was not seen whole may hide names. One that is seen and is
/// illegal is a Fail already; none seen is never a pass.
#[test]
fn rest_on_a_photo_with_names_unseen() {
    let strict = closed(vec![absent()]);
    let ada = ("name", AbsVal::known("Ada"));

    // Only `age` was seen. It is not listed and it is there: illegal, whatever else.
    let (fails, _) = score(&strict, &seen_of(&[("age", AbsVal::num(5.0))]));
    assert!(fails.iter().any(|f| f.starts_with("age")), "{fails:?}");

    // Nothing extra was seen. Other names may still exist: no Fail, and no pass.
    let (fails, open) = score(&strict, &seen_of(std::slice::from_ref(&ada)));
    assert!(fails.is_empty());
    assert!(open.iter().any(|f| f.contains("not seen")), "{open:?}");

    // An extra name seen and known to be absent is fine; the rest is still open.
    let (fails, open) = score(&strict, &seen_of(&[ada, ("age", AbsVal::Absent)]));
    assert!(fails.is_empty() && !open.is_empty());
}

#[test]
fn rest_follows_a_nested_record() {
    let s = schema(vec![field("user", vec![nested(closed(vec![absent()]))])]);
    let user = |members: &[(&str, AbsVal)]| ValueCtx::default().seen("user", AbsVal::Whole(msg(members)));
    assert_eq!(score(&s, &user(&[("name", AbsVal::known("Ada"))])), (vec![], vec![]));
    let (fails, _) = score(&s, &user(&[("name", AbsVal::known("Ada")), ("age", AbsVal::num(5.0))]));
    assert!(fails[0].starts_with("user.age"), "{fails:?}");
}

// ---- each_from: the items after the first few

#[test]
fn each_from_scores_the_items_from_one_place_on() {
    // ["a", 1, 2, …]: a string, then numbers.
    let tail = || Invariant::All(vec![item(0, is(Kind::String)), each_from(1, is(Kind::Number))]);
    let s = |x: &str| AbsVal::known(x);
    let n = AbsVal::num;
    assert_eq!(on(tail(), list(&[s("a")])), PASS, "no items after the first is no item to be wrong");
    assert_eq!(on(tail(), list(&[s("a"), n(1.0), n(2.0)])), PASS);
    assert_eq!(on(tail(), list(&[s("a"), n(1.0), s("x")])), FAIL);
    // the first place is not the tail's business
    assert_eq!(on(each_from(1, is(Kind::Number)), list(&[s("a"), n(1.0)])), PASS);
    let sc = schema(vec![field("xs", vec![tail()])]);
    let (fails, _) = score(&sc, &ValueCtx::default().seen("xs", list(&[s("a"), n(1.0), s("x")])));
    assert!(fails[0].contains("`xs[2]`"), "{fails:?}");
}

// ---- one: exactly one option fits

#[test]
fn one_is_exactly_one_option() {
    let rule = || Invariant::One(vec![is(Kind::String), is(Kind::Number), one_of_atoms(vec!["a".into()])]);
    assert_eq!(on(rule(), AbsVal::known("b")), PASS, "a string, and nothing else");
    assert_eq!(on(rule(), AbsVal::num(5.0)), PASS);
    assert_eq!(on(rule(), AbsVal::known("a")), FAIL, "a string and also \"a\": two fit");
    assert_eq!(on(rule(), AbsVal::bool(true)), FAIL, "none fits");
    assert_eq!(on(rule(), AbsVal::Unknown), CANNOT_TELL);

    let s = schema(vec![field("x", vec![rule()])]);
    let (fails, _) = score(&s, &ValueCtx::default().lit("x", "a"));
    assert!(fails[0].contains("fits 2 of 3 options"), "{fails:?}");
    let (fails, _) = score(&s, &ValueCtx::default().seen("x", AbsVal::bool(true)));
    assert!(fails[0].contains("fits none of 3 options"), "{fails:?}");
}

/// An option that cannot be decided might be the second one that fits — or the
/// only one. Either way there is no verdict, unless two fit already.
#[test]
fn one_with_an_option_it_cannot_decide() {
    let unsure = || -> Invariant { refine_score(|_| undecidable("host is down")).into() };
    // (`unsure` is a rule about a string, so it is asked about strings.)
    let rule = Invariant::One(vec![is(Kind::String), unsure()]);
    assert_eq!(on(rule, AbsVal::known("s")), CANNOT_TELL, "one fits; the other might");
    let rule = Invariant::One(vec![is(Kind::Number), unsure()]);
    assert_eq!(on(rule, AbsVal::known("s")), CANNOT_TELL, "none fits yet; the other might");
    let two = Invariant::One(vec![is(Kind::String), one_of(&["a"]), unsure()]);
    assert_eq!(on(two, AbsVal::known("a")), FAIL, "two fit already, whatever the third says");
}

// ---- a rule with a name, used inside itself

/// A tree: a number, and a list of trees.
fn tree() -> (Rule, Invariant) {
    let tree = Rule::named("Tree");
    let node = schema(vec![
        field("v", vec![is(Kind::Number)]),
        field("kids", vec![each(tree.used())]),
    ]);
    tree.bind(Invariant::All(vec![shape(Form::Record), nested(node)]));
    let used = tree.used();
    (tree, used)
}

fn node(v: AbsVal, kids: &[AbsVal]) -> AbsVal {
    AbsVal::Whole(msg(&[("v", v), ("kids", list(kids))]))
}

#[test]
fn a_named_rule_can_be_used_inside_itself() {
    let (_tree, rule) = tree();
    let leaf = |n: f64| node(AbsVal::num(n), &[]);
    assert_eq!(on(rule.clone(), leaf(1.0)), PASS);
    assert_eq!(on(rule.clone(), node(AbsVal::num(1.0), &[leaf(2.0), node(AbsVal::num(3.0), &[leaf(4.0)])])), PASS);
    // wrong three levels down
    let deep = node(AbsVal::num(1.0), &[node(AbsVal::num(2.0), &[node(AbsVal::known("x"), &[])])]);
    assert_eq!(on(rule.clone(), deep), FAIL);
    // a kid that is not a tree at all
    assert_eq!(on(rule.clone(), node(AbsVal::num(1.0), &[AbsVal::num(2.0)])), FAIL);
    // a part that was not read is a part that is not judged
    assert_eq!(on(rule, node(AbsVal::num(1.0), &[AbsVal::Unknown])), CANNOT_TELL);
}

/// A rule that is only itself never reaches the value. That is not a pass and
/// not a fail — and it is not a crash.
#[test]
fn a_rule_that_never_reaches_the_value_is_cut_off() {
    let knot = Rule::named("Knot");
    knot.bind(knot.used());
    assert_eq!(on(knot.used(), AbsVal::known("x")), CANNOT_TELL);
    // a rule nobody gave a body to is the same: nothing to score with
    assert_eq!(on(Rule::named("Empty").used(), AbsVal::known("x")), CANNOT_TELL);
}

// ---- eq_field: one slot equals another place in the same photo

/// `(fails, cannot tell)` for `name eq_field(other)` on a two-field photo.
fn eq_on(name_val: AbsVal, other: &str, other_val: Option<AbsVal>) -> (usize, usize) {
    let s = schema(vec![
        field("name", vec![eq_field(other)]),
        field("kind", vec![]),
    ]);
    let mut ctx = ValueCtx::default().seen("name", name_val);
    if let Some(v) = other_val {
        ctx = ctx.seen("kind", v);
    }
    let (fails, open) = score(&s, &ctx);
    (fails.len(), open.len())
}

#[test]
fn equal_passes_and_unequal_fails_with_kinds_kept_apart() {
    assert_eq!(eq_on(AbsVal::known("hi"), "kind", Some(AbsVal::known("hi"))), PASS);
    assert_eq!(eq_on(AbsVal::known("hi"), "kind", Some(AbsVal::known("bye"))), FAIL);
    assert_eq!(eq_on(AbsVal::num(5.0), "kind", Some(AbsVal::num(5.0))), PASS);
    // 5 is not the "5" that spells it
    assert_eq!(eq_on(AbsVal::num(5.0), "kind", Some(AbsVal::known("5"))), FAIL);
    // both not there is equal; one there is not
    assert_eq!(eq_on(AbsVal::Absent, "kind", Some(AbsVal::Absent)), PASS);
    assert_eq!(eq_on(AbsVal::known("hi"), "kind", Some(AbsVal::Absent)), FAIL);
    assert_eq!(eq_on(AbsVal::Absent, "kind", Some(AbsVal::known("hi"))), FAIL);
}

#[test]
fn a_hole_on_either_side_is_undecidable_never_a_guess() {
    assert_eq!(eq_on(AbsVal::known("hi"), "kind", Some(AbsVal::Unknown)), CANNOT_TELL);
    assert_eq!(eq_on(AbsVal::Unknown, "kind", Some(AbsVal::known("hi"))), CANNOT_TELL);
    assert_eq!(eq_on(AbsVal::known("hi"), "kind", None), CANNOT_TELL, "the other side unobserved");
    assert_eq!(eq_on(AbsVal::known("hi"), "nowhere", None), CANNOT_TELL);
}

/// Each member of a `OneOf` really happens on some path: one unequal pair on
/// a real path is a Fail, and equality must hold on every path to pass.
#[test]
fn a_one_of_on_either_side_is_paths_not_a_set() {
    let both = |a: &[&str], b: &[&str]| {
        eq_on(
            AbsVal::OneOf(a.iter().map(|s| s.to_string()).collect()),
            "kind",
            Some(AbsVal::OneOf(b.iter().map(|s| s.to_string()).collect())),
        )
    };
    assert_eq!(eq_on(AbsVal::known("hi"), "kind", Some(AbsVal::OneOf(["hi".into()].into()))), PASS);
    assert_eq!(eq_on(AbsVal::known("hi"), "kind", Some(AbsVal::OneOf(["hi".into(), "bye".into()].into()))), FAIL);
    assert_eq!(both(&["hi"], &["hi"]), PASS);
    assert_eq!(both(&["hi", "bye"], &["hi", "bye"]), FAIL, "the (hi, bye) path really runs");
}

#[test]
fn records_compare_whole_and_an_observed_record_cannot_claim_equality() {
    let whole = |code: &str| AbsVal::Whole(msg(&[("code", AbsVal::known(code))]));
    assert_eq!(eq_on(whole("05"), "kind", Some(whole("05"))), PASS);
    assert_eq!(eq_on(whole("05"), "kind", Some(whole("06"))), FAIL);
    let seen = AbsVal::Record(msg(&[("code", AbsVal::known("05"))]));
    assert_eq!(eq_on(seen, "kind", Some(whole("05"))), CANNOT_TELL, "unseen names may differ");
}

/// The other side is a dotted path: into a record member, through a flat key
/// that itself contains dots, and into a `Whole` whose missing member is
/// Absent — not unobserved.
#[test]
fn the_other_side_may_be_a_path_into_the_photo() {
    let pk = |s: &str| AbsVal::known(s);
    let acct = |owner: &str| AbsVal::Whole(msg(&[("pubkey", pk(owner))]));
    let s = schema(vec![
        field("maker", vec![eq_field("accounts.maker.pubkey")]),
        field("accounts.maker", vec![]),
    ]);
    let ctx = ValueCtx::default()
        .seen("maker", pk("A1"))
        .seen("accounts.maker", acct("A1"));
    assert_eq!(score(&s, &ctx), (vec![], vec![]));
    let ctx = ValueCtx::default()
        .seen("maker", pk("A1"))
        .seen("accounts.maker", acct("B2"));
    let (fails, _) = score(&s, &ctx);
    assert_eq!(fails.len(), 1, "{fails:?}");
    assert!(fails[0].starts_with("maker"), "{fails:?}");
    // a Whole without the member: surely not there — unequal to a present value
    let ctx = ValueCtx::default()
        .seen("maker", pk("A1"))
        .seen("accounts.maker", AbsVal::Whole(msg(&[])));
    assert_eq!(score(&s, &ctx).0.len(), 1);
    // an observed record without the member: not looked at
    let ctx = ValueCtx::default()
        .seen("maker", pk("A1"))
        .seen("accounts.maker", AbsVal::Record(msg(&[])));
    let (fails, open) = score(&s, &ctx);
    assert!(fails.is_empty() && open.len() == 1, "{fails:?} {open:?}");
    // descending into a scalar: a string surely has no member
    let ctx = ValueCtx::default()
        .seen("maker", pk("A1"))
        .seen("accounts.maker", pk("A1"));
    assert_eq!(score(&s, &ctx).0.len(), 1, "A1 has no .pubkey, which is not there, which is unequal");
}

/// The scored side resolves the same way: a Field may name a dotted place.
#[test]
fn the_scored_slot_may_be_a_dotted_place_too() {
    let s = schema(vec![field(
        "accounts.escrow.maker",
        vec![eq_field("accounts.maker.pubkey")],
    )]);
    let escrow = |maker: &str| AbsVal::Whole(msg(&[("maker", AbsVal::known(maker))]));
    let acct = |pk: &str| AbsVal::Whole(msg(&[("pubkey", AbsVal::known(pk))]));
    let photo = |m: &str, p: &str| {
        ValueCtx::default()
            .seen("accounts.escrow", escrow(m))
            .seen("accounts.maker", acct(p))
    };
    assert_eq!(score(&s, &photo("A1", "A1")), (vec![], vec![]));
    let (fails, _) = score(&s, &photo("A1", "B2"));
    assert_eq!(fails.len(), 1, "{fails:?}");
    assert!(fails[0].contains("accounts.escrow.maker"), "{fails:?}");
}

#[test]
fn a_camera_can_state_a_number() {
    use conformance_lang::Fact;
    let ctx = ValueCtx::default().put("m", Fact::Num(3.0));
    assert_eq!(ctx.values.get("m"), Some(&AbsVal::num(3.0)));
}

// ---- ordered comparison: le / lt / ge / gt against another place
//
// Order is a fact about numbers. A Known side that is not a number surely has
// no place in an order — that is a Fail, not a shrug — and "11" < "3" as text
// is exactly the wrong verdict the kinds law exists to forbid.

fn cmp_on(rule: Invariant, left: AbsVal, right: AbsVal) -> (usize, usize) {
    let s = schema(vec![field("m", vec![rule]), field("n", vec![])]);
    let ctx = ValueCtx::default().seen("m", left).seen("n", right);
    let (fails, open) = score(&s, &ctx);
    (fails.len(), open.len())
}

#[test]
fn order_holds_on_numbers_and_each_bound_reads_as_written() {
    let n = AbsVal::num;
    assert_eq!(cmp_on(le_field("n"), n(2.0), n(3.0)), PASS);
    assert_eq!(cmp_on(le_field("n"), n(3.0), n(3.0)), PASS, "le is inclusive");
    assert_eq!(cmp_on(le_field("n"), n(4.0), n(3.0)), FAIL);
    assert_eq!(cmp_on(lt_field("n"), n(3.0), n(3.0)), FAIL, "lt is strict");
    assert_eq!(cmp_on(ge_field("n"), n(3.0), n(3.0)), PASS);
    assert_eq!(cmp_on(ge_field("n"), n(2.0), n(3.0)), FAIL);
    // the digits lie: as text "11" < "3"
    assert_eq!(cmp_on(le_field("n"), n(3.0), n(11.0)), PASS);
}

#[test]
fn order_is_about_numbers_and_nothing_else() {
    let n = AbsVal::num;
    assert_eq!(cmp_on(le_field("n"), AbsVal::known("3"), n(11.0)), FAIL, "\"3\" is not a number");
    assert_eq!(cmp_on(le_field("n"), n(3.0), AbsVal::known("11")), FAIL);
    assert_eq!(cmp_on(le_field("n"), AbsVal::Absent, n(3.0)), FAIL, "nothing has no place in an order");
    assert_eq!(cmp_on(le_field("n"), AbsVal::Absent, AbsVal::Absent), FAIL);
    assert_eq!(cmp_on(le_field("n"), AbsVal::bool(true), n(3.0)), FAIL);
    // holes are still holes
    assert_eq!(cmp_on(le_field("n"), AbsVal::Unknown, n(3.0)), CANNOT_TELL);
    assert_eq!(cmp_on(le_field("n"), n(2.0), AbsVal::Unknown), CANNOT_TELL);
    let s = schema(vec![field("m", vec![le_field("n")])]);
    let (fails, open) = score(&s, &ValueCtx::default().seen("m", AbsVal::num(2.0)));
    assert!(fails.is_empty() && open.len() == 1, "the other side unobserved");
}

#[test]
fn eq_field_is_the_same_arm_and_still_compares_any_kind() {
    assert_eq!(cmp_on(eq_field("n"), AbsVal::known("hi"), AbsVal::known("hi")), PASS);
    assert_eq!(cmp_on(eq_field("n"), AbsVal::Absent, AbsVal::Absent), PASS, "eq keeps its own law");
}
