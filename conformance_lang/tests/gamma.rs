//! γ — Scott's information order + the two laws of Eval.
//!
//! ```text
//! Slot (is anything here?)
//!   Unseen { except }     not looked at yet — anything not in `except`, including Absent
//!   Absent                looked: nothing here
//!   Present(Partial)      looked: something here
//!
//! Partial (what is here?)
//!   Unseen { except }     here, value not seen — any value not in `except`, never Absent
//!   Scalar(Atom)          "hi", 5, true, null
//!   List([Slot])          a list, item by item
//!   Object { fields, others: Unseen | Absent }
//! ```
//!
//! γ(photo) = { full value v | photo ⊑ v }.
//! Eval obeys two laws:
//!   1. Right on full values: on a hole-free photo (`others: Absent`, no `Unseen`),
//!      any verdict Eval gives is the true answer (and data rules always decide).
//!   2. Monotone: if `x ⊑ y`, then `Eval(x) ⊑ Eval(y)` — learning more turns
//!      `CannotTell` into `Pass` or `Fail`, and never flips `Pass` ↔ `Fail`.

use std::collections::{BTreeMap, BTreeSet};

use conformance_lang::{
    absent, defined, each, each_from, eq_field, eval_schema, is, item, le_field, length,
    lt_field, one_of, one_of_atoms, or_absent, pred_defined, pred_eq, pred_in, pred_not, refine,
    shape, unique, when, Atom, Field, FindingKind, Form, Invariant, Kind, Locator, Object, Others,
    Partial, Predicate, Schema, Slot, ValueCtx,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Pass,
    Fail,
    CannotTell,
}

impl Answer {
    fn leq(self, other: Answer) -> bool {
        self == Answer::CannotTell || self == other
    }
}

/// Score one rule on `name`, with `kind` as the other field conditions may read.
fn answer_on(schema: &Schema, ctx: &ValueCtx) -> Answer {
    let report = eval_schema(schema, ctx, None);
    if report.fails().next().is_some() {
        Answer::Fail
    } else if report
        .findings
        .iter()
        .any(|f| f.kind == FindingKind::Undecidable)
    {
        Answer::CannotTell
    } else {
        Answer::Pass
    }
}

fn slot_schema(field_name: &str, rule: &Invariant) -> Schema {
    Schema {
        name: "Msg".into(),
        width: None,
        fields: vec![Field {
            name: field_name.into(),
            locator: Locator::Path(field_name.into()),
            invariants: vec![rule.clone()],
            wire: None,
        }],
        rest: None,
        rewrites: vec![],
    }
}

fn rules(kind_field: &str) -> Vec<(&'static str, Invariant)> {
    let is_hi = || pred_eq(kind_field, "hi");
    let all = Invariant::All;
    let any = Invariant::Any;
    vec![
        ("one_of(hi, bye)", one_of(&["hi", "bye"])),
        ("one_of(hi)", one_of(&["hi"])),
        ("defined", defined()),
        ("absent", absent()),
        ("shape(scalar)", shape(Form::Scalar)),
        ("shape(array)", shape(Form::Array)),
        ("shape(record)", shape(Form::Record)),
        ("unique", unique()),
        ("refine(== hi)", refine(|s| s == "hi").into()),
        ("or_absent(one_of(hi))", or_absent(one_of(&["hi"]))),
        (
            "all(defined, one_of(hi))",
            all(vec![defined(), one_of(&["hi"])]),
        ),
        (
            "all(one_of(hi), defined)",
            all(vec![one_of(&["hi"]), defined()]),
        ),
        (
            "all(refine, one_of(hi, bye))",
            all(vec![refine(|s| s == "hi").into(), one_of(&["hi", "bye"])]),
        ),
        (
            "any(absent, one_of(hi, bye))",
            any(vec![absent(), one_of(&["hi", "bye"])]),
        ),
        (
            "any(one_of(hi), one_of(bye))",
            any(vec![one_of(&["hi"]), one_of(&["bye"])]),
        ),
        (
            "one(one_of(hi), is(number))",
            Invariant::One(vec![one_of(&["hi"]), is(Kind::Number)]),
        ),
        ("when(kind == hi, defined)", when(is_hi(), defined())),
        ("when(kind == hi, absent)", when(is_hi(), absent())),
        (
            "when(kind != hi, absent)",
            when(pred_not(is_hi()), absent()),
        ),
        (
            "when(kind in [hi, bye], one_of(x))",
            when(pred_in(kind_field, &["hi", "bye"]), one_of(&["x"])),
        ),
        (
            "when(defined(kind), defined)",
            when(pred_defined(kind_field), defined()),
        ),
        (
            "when(not defined(kind), absent)",
            when(pred_not(pred_defined(kind_field)), absent()),
        ),
        (
            "when(kind == hi and defined(name), one_of(hi))",
            when(
                Predicate::And(vec![is_hi(), pred_defined("name")]),
                one_of(&["hi"]),
            ),
        ),
        (
            "when(kind == hi or kind == bye, defined)",
            when(
                Predicate::Or(vec![is_hi(), pred_eq(kind_field, "bye")]),
                defined(),
            ),
        ),
        (
            "when(kind == hi, when(defined(name), one_of(hi)))",
            when(is_hi(), when(pred_defined("name"), one_of(&["hi"]))),
        ),
        (
            "all(when(kind == hi, defined), when(kind == bye, absent))",
            all(vec![
                when(is_hi(), defined()),
                when(pred_eq(kind_field, "bye"), absent()),
            ]),
        ),
        (
            "any(when(kind == hi, defined), absent)",
            any(vec![when(is_hi(), defined()), absent()]),
        ),
        // data words + list rules
        ("is(string)", is(Kind::String)),
        ("is(number)", is(Kind::Number)),
        ("is(boolean)", is(Kind::Boolean)),
        ("is(null)", is(Kind::Null)),
        (
            "in(hi, 5)",
            one_of_atoms(vec!["hi".into(), Atom::Num(5.0)]),
        ),
        ("length(min 1, max 2)", length(Some(1), Some(2))),
        ("length(min 2)", length(Some(2), None)),
        ("length(max 2)", length(None, Some(2))),
        ("any(is(string), absent)", any(vec![is(Kind::String), absent()])),
        (
            "any(all(is(string), length(max 2)), is(null))",
            any(vec![
                all(vec![is(Kind::String), length(None, Some(2))]),
                is(Kind::Null),
            ]),
        ),
        (
            "when(kind == hi, length(min 3))",
            when(is_hi(), length(Some(3), None)),
        ),
        ("each(is(string))", each(is(Kind::String))),
        ("each_from(1, is(string))", each_from(1, is(Kind::String))),
        ("item(0, one_of(hi))", item(0, one_of(&["hi"]))),
        ("item(1, absent)", item(1, absent())),
        ("eq_field(kind)", eq_field(kind_field)),
        (
            "when(kind == hi, eq_field(kind))",
            when(is_hi(), eq_field(kind_field)),
        ),
        ("any(eq_field(kind), absent)", any(vec![eq_field(kind_field), absent()])),
        ("le_field(kind)", le_field(kind_field)),
        (
            "when(defined(kind), lt_field(kind))",
            when(pred_defined(kind_field), lt_field(kind_field)),
        ),
    ]
}

fn ex(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

/// Blur a single `Slot` into every `Slot` below it (`b ⊑ slot`), over our
/// finite test vocabulary.
fn blur_slot(slot: &Slot) -> Vec<Slot> {
    let mut out = vec![slot.clone(), Slot::unseen()];
    let excepts = [ex(&["hi"]), ex(&["bye"]), ex(&["hi", "bye"])];
    match slot {
        Slot::Absent => {
            for set in excepts {
                out.push(Slot::unseen_except(set));
            }
        }
        Slot::Present(p) => {
            // `Present` allows `Present(Partial::Unseen)` and `Unseen`, with
            // any `except` set that does not forbid `p` if `p` is a string.
            let allowed_ex = |set: &BTreeSet<String>| match p {
                Partial::Scalar(Atom::Str(s)) => !set.contains(s),
                _ => true,
            };
            out.push(Slot::unknown());
            for set in &excepts {
                if allowed_ex(set) {
                    out.push(Slot::unseen_except(set.clone()));
                    out.push(Slot::Present(Partial::Unseen(set.clone())));
                }
            }
            if let Partial::List(items) = p {
                // Blur one or all list items recursively.
                if items.len() == 1 {
                    for a in blur_slot(&items[0]) {
                        out.push(Slot::list(vec![a]));
                    }
                } else if items.len() == 2 {
                    let b0 = blur_slot(&items[0]);
                    let b1 = blur_slot(&items[1]);
                    // Blur item 0, item 1, or both with coarse blurs to keep the matrix fast.
                    for a in &b0 {
                        out.push(Slot::list(vec![a.clone(), items[1].clone()]));
                    }
                    for b in &b1 {
                        out.push(Slot::list(vec![items[0].clone(), b.clone()]));
                    }
                    for a in [Slot::unseen(), Slot::unknown(), Slot::unseen_except(ex(&["hi"]))] {
                        for b in [Slot::unseen(), Slot::unknown(), Slot::unseen_except(ex(&["hi"]))]
                        {
                            if a.leq(&items[0]) && b.leq(&items[1]) {
                                out.push(Slot::list(vec![a.clone(), b]));
                            }
                        }
                    }
                }
            }
        }
        Slot::Unseen(_) => {}
    }
    out
}

fn scalar_vocab() -> Vec<Slot> {
    vec![
        Slot::Absent,
        Slot::known("hi"),
        Slot::known("bye"),
        Slot::known("x"),
        Slot::num(5.0),
        Slot::bool(true),
        Slot::null(),
    ]
}

fn list_vocab() -> Vec<Slot> {
    let items = [Slot::known("hi"), Slot::known("bye"), Slot::num(5.0)];
    let mut lists = vec![Slot::list(vec![])];
    for a in &items {
        lists.push(Slot::list(vec![a.clone()]));
        for b in &items {
            lists.push(Slot::list(vec![a.clone(), b.clone()]));
        }
    }
    lists
}

fn closed_ctx(kind: Slot, name: Slot) -> ValueCtx {
    ValueCtx::closed().seen("kind", kind).seen("name", name)
}

#[test]
fn order_axioms_hold_for_slots_and_objects() {
    let mut pool = scalar_vocab();
    pool.extend(list_vocab());
    pool.extend([
        Slot::unseen(),
        Slot::unseen_except(ex(&["hi"])),
        Slot::unseen_except(ex(&["hi", "bye"])),
        Slot::unknown(),
        Slot::Present(Partial::Unseen(ex(&["hi"]))),
        Slot::list(vec![Slot::known("hi"), Slot::unseen()]),
        Slot::list(vec![Slot::known("hi"), Slot::unknown()]),
    ]);
    // Reflexivity and transitivity.
    for a in &pool {
        assert!(a.leq(a), "reflexive: {a:?}");
        for b in &pool {
            if a.leq(b) {
                for c in &pool {
                    if b.leq(c) {
                        assert!(a.leq(c), "transitive: {a:?} <= {b:?} <= {c:?}");
                    }
                }
            }
        }
    }
    // Unseen != Absent, Unknown != Absent, Unseen <= Present(Unseen).
    assert!(Slot::unseen().leq(&Slot::Absent));
    assert!(Slot::unseen().leq(&Slot::unknown()));
    assert!(!Slot::Absent.leq(&Slot::unknown()));
    assert!(!Slot::unknown().leq(&Slot::Absent));
    assert!(Slot::unseen_except(ex(&["hi"])).leq(&Slot::Absent));
    assert!(Slot::unseen_except(ex(&["hi"])).leq(&Slot::known("bye")));
    assert!(!Slot::unseen_except(ex(&["hi"])).leq(&Slot::known("hi")));

    // Closed object: explicit Absent key and missing key are the same point.
    let c_empty = Object::closed();
    let c_absent = Object::with_fields(
        BTreeMap::from([("x".into(), Slot::Absent)]),
        Others::Absent,
    );
    assert!(c_empty.leq(&c_absent));
    assert!(c_absent.leq(&c_empty));
    assert!(Object::open().leq(&c_empty));
    assert!(!c_empty.leq(&Object::open()));
}

fn full_kinds() -> Vec<Slot> {
    vec![
        Slot::Absent,
        Slot::known("hi"),
        Slot::known("bye"),
        Slot::num(5.0),
        Slot::list(vec![Slot::known("hi")]),
        Slot::whole(BTreeMap::from([("k".into(), Slot::known("hi"))])),
    ]
}

#[test]
fn full_values_of_scalars_and_lists_always_decide() {
    let kinds = full_kinds();
    let mut names = scalar_vocab();
    names.extend(list_vocab());

    for (rname, rule) in rules("kind") {
        let schema = slot_schema("name", &rule);
        for kind in &kinds {
            for name in &names {
                let ctx = closed_ctx(kind.clone(), name.clone());
                assert_ne!(
                    answer_on(&schema, &ctx),
                    Answer::CannotTell,
                    "{rname} on full value kind={kind:?}, name={name:?}"
                );
            }
        }
    }
}

#[test]
fn eval_is_monotone_across_scalars_lists_and_excepts() {
    let kinds = full_kinds();
    let mut names = scalar_vocab();
    names.extend(list_vocab());

    let mut checked = 0usize;
    let mut decided_blurred = 0usize;
    let mut broken = Vec::new();

    for (rname, rule) in rules("kind") {
        let schema = slot_schema("name", &rule);
        for kind in &kinds {
            let kind_blurs = blur_slot(kind);
            for name in &names {
                let full_ctx = closed_ctx(kind.clone(), name.clone());
                let truth = answer_on(&schema, &full_ctx);
                let name_blurs = blur_slot(name);

                for kb in &kind_blurs {
                    for nb in &name_blurs {
                        assert!(kb.leq(kind) && nb.leq(name), "blur must be <= full");
                        for others in [Others::Unseen, Others::Absent] {
                            let mut blurred = ValueCtx {
                                root: Object::with_fields(BTreeMap::new(), others),
                                wire: BTreeMap::new(),
                            };
                            if !kb.is_unseen_empty() || others == Others::Absent {
                                blurred.root.fields.insert("kind".into(), kb.clone());
                            }
                            if !nb.is_unseen_empty() || others == Others::Absent {
                                blurred.root.fields.insert("name".into(), nb.clone());
                            }
                            assert!(
                                blurred.root.leq(&full_ctx.root),
                                "blurred {:?} must be <= full {:?}",
                                blurred.root,
                                full_ctx.root
                            );
                            let said = answer_on(&schema, &blurred);
                            checked += 1;
                            if said != Answer::CannotTell {
                                decided_blurred += 1;
                            }
                            if !said.leq(truth) {
                                broken.push(format!(
                                    "{rname}: blurred ({others:?}, kind={kb:?}, name={nb:?}) said {said:?}, but full (kind={kind:?}, name={name:?}) is {truth:?}"
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        broken.is_empty(),
        "{} of {checked} checks broke monotonicity:\n  {}",
        broken.len(),
        broken.join("\n  ")
    );
    assert!(checked > 10_000, "too few checks: {checked}");
    assert!(decided_blurred > 0);
    println!("monotone scalars+lists+except: {checked} checked, {decided_blurred} decided, 0 broken");
}

#[test]
fn eval_is_monotone_through_objects() {
    let kinds = full_kinds();
    let names = [
        Slot::Absent,
        Slot::known("hi"),
        Slot::known("bye"),
        Slot::num(5.0),
        Slot::list(vec![Slot::known("hi"), Slot::known("hi")]),
        Slot::list(vec![Slot::known("hi"), Slot::known("bye")]),
    ];

    let wrap = |obj: Object, root_others: Others| ValueCtx {
        root: Object::with_fields(
            BTreeMap::from([("pre".into(), Slot::Present(Partial::Object(obj)))]),
            root_others,
        ),
        wire: BTreeMap::new(),
    };

    let mut checked = 0usize;
    let mut broken = Vec::new();
    for (rname, rule) in rules("pre.kind") {
        let schema = slot_schema("pre.name", &rule);
        for kind in &kinds {
            let k_blurs = blur_slot(kind);
            for name in &names {
                let full_obj = Object::with_fields(
                    BTreeMap::from([("kind".into(), kind.clone()), ("name".into(), name.clone())]),
                    Others::Absent,
                );
                let full_ctx = wrap(full_obj.clone(), Others::Absent);
                let truth = answer_on(&schema, &full_ctx);
                assert_ne!(truth, Answer::CannotTell, "{rname} on full object");

                for kb in &k_blurs {
                    for nb in blur_slot(name) {
                        for obj_others in [Others::Unseen, Others::Absent] {
                            let mut fields = BTreeMap::new();
                            if !kb.is_unseen_empty() || obj_others == Others::Absent {
                                fields.insert("kind".into(), kb.clone());
                            }
                            if !nb.is_unseen_empty() || obj_others == Others::Absent {
                                fields.insert("name".into(), nb.clone());
                            }
                            let b_obj = Object::with_fields(fields, obj_others);
                            assert!(b_obj.leq(&full_obj));
                            let b_ctx = wrap(b_obj, Others::Unseen);
                            let said = answer_on(&schema, &b_ctx);
                            checked += 1;
                            if !said.leq(truth) {
                                broken.push(format!(
                                    "{rname} through object ({obj_others:?}, kind={kb:?}, name={nb:?}): said {said:?}, truth {truth:?}"
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        broken.is_empty(),
        "{} of {checked} object checks broke monotonicity:\n  {}",
        broken.len(),
        broken.join("\n  ")
    );
    println!("monotone through objects: {checked} checked, 0 broken");
}
