//! γ — what each photo stands for — and the two duties it gives Eval.
//!
//! A photo is a label on a closed box. γ says what could be inside:
//!
//! ```text
//! Known a      exactly a
//! OneOf {…}    each of these, and each one really happens on some path
//! Unknown      some value that is there; any value
//! Absent       not there
//! (no key)     anything at all, including not there
//! ```
//!
//! Eval may say **Pass** only if everything in the box is legal, and **Fail**
//! only if nothing in the box is legal. This test does not trust a reading of
//! `check.rs`: it opens every box. For every rule and every photo below, it
//! scores each real value the photo could stand for, and holds the photo's own
//! answer to those.

use conformance_lang::{
    absent, defined, each, eq_field, eval_schema, is, length, one_of, one_of_atoms, or_absent,
    pred_defined, pred_eq, pred_in, pred_not, refine, shape, unique, when, AbsVal, Field,
    FindingKind, Form, Invariant, Kind, Locator, Predicate, Schema, ValueCtx,
};

/// A real value of one field: a string, or not there.
type Real = Option<&'static str>;

/// Enough strings to tell the rules apart: two the rules name, one they do not.
const STRINGS: [&str; 3] = ["hi", "bye", "x"];

#[derive(Clone, Debug)]
enum Label {
    NoKey,
    Absent,
    Unknown,
    Known(&'static str),
    OneOf(Vec<&'static str>),
}

impl Label {
    fn every() -> Vec<Label> {
        let mut all = vec![Label::NoKey, Label::Absent, Label::Unknown];
        all.extend(STRINGS.map(Label::Known));
        all.extend([
            Label::OneOf(vec!["hi", "bye"]),
            Label::OneOf(vec!["hi", "x"]),
            Label::OneOf(vec!["bye", "x"]),
            Label::OneOf(vec!["hi", "bye", "x"]),
        ]);
        all
    }

    /// γ, as separate boxes. A `OneOf` is one box per member, because each
    /// member is its own path. Every other label is a single box.
    fn boxes(&self) -> Vec<Vec<Real>> {
        let there = || STRINGS.iter().map(|s| Some(*s));
        match self {
            Label::NoKey => vec![there().chain([None]).collect()],
            Label::Absent => vec![vec![None]],
            Label::Unknown => vec![there().collect()],
            Label::Known(s) => vec![vec![Some(*s)]],
            Label::OneOf(members) => members.iter().map(|s| vec![Some(*s)]).collect(),
        }
    }

    fn write(&self, ctx: ValueCtx, field: &str) -> ValueCtx {
        match self {
            Label::NoKey => ctx,
            Label::Absent => ctx.absent(field),
            Label::Unknown => ctx.unknown(field),
            Label::Known(s) => ctx.lit(field, *s),
            Label::OneOf(members) => ctx.one_of(field, members.iter().copied()),
        }
    }
}

fn exact(ctx: ValueCtx, field: &str, value: Real) -> ValueCtx {
    match value {
        Some(s) => ctx.lit(field, s),
        None => ctx.absent(field),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Answer {
    Pass,
    Fail,
    CannotTell,
}

/// One rule on `name`. `kind` is the other field its conditions may read.
fn answer(rule: &Invariant, ctx: &ValueCtx) -> Answer {
    let schema = Schema {
        name: "Msg".into(),
        width: None,
        fields: vec![Field {
            name: "name".into(),
            locator: Locator::Path("name".into()),
            invariants: vec![rule.clone()],
            wire: None,
        }],
        rest: None,
        rewrites: vec![],
    };
    let report = eval_schema(&schema, ctx, None);
    if report.fails().next().is_some() {
        Answer::Fail
    } else if report.findings.iter().any(|f| f.kind == FindingKind::Undecidable) {
        Answer::CannotTell
    } else {
        Answer::Pass
    }
}

fn rules() -> Vec<(&'static str, Invariant)> {
    let is_hi = || pred_eq("kind", "hi");
    let all = Invariant::All;
    let any = Invariant::Any;
    vec![
        ("one_of(hi, bye)", one_of(&["hi", "bye"])),
        ("defined", defined()),
        ("absent", absent()),
        ("shape(scalar)", shape(Form::Scalar)),
        ("shape(array)", shape(Form::Array)),
        ("unique", unique()),
        ("refine(== hi)", refine(|s| s == "hi").into()),
        ("or_absent(one_of(hi))", or_absent(one_of(&["hi"]))),
        ("all(defined, one_of(hi))", all(vec![defined(), one_of(&["hi"])])),
        ("all(one_of(hi), defined)", all(vec![one_of(&["hi"]), defined()])),
        ("all(refine, one_of(hi, bye))", all(vec![refine(|s| s == "hi").into(), one_of(&["hi", "bye"])])),
        ("any(absent, one_of(hi, bye))", any(vec![absent(), one_of(&["hi", "bye"])])),
        ("any(one_of(hi), one_of(bye))", any(vec![one_of(&["hi"]), one_of(&["bye"])])),
        ("when(kind == hi, defined)", when(is_hi(), defined())),
        ("when(kind == hi, absent)", when(is_hi(), absent())),
        ("when(kind != hi, absent)", when(pred_not(is_hi()), absent())),
        ("when(kind in [hi, bye], one_of(x))", when(pred_in("kind", &["hi", "bye"]), one_of(&["x"]))),
        ("when(defined(kind), defined)", when(pred_defined("kind"), defined())),
        ("when(not defined(kind), absent)", when(pred_not(pred_defined("kind")), absent())),
        (
            "when(kind == hi and defined(name), one_of(hi))",
            when(Predicate::And(vec![is_hi(), pred_defined("name")]), one_of(&["hi"])),
        ),
        (
            "when(defined(name) and kind == hi, one_of(hi))",
            when(Predicate::And(vec![pred_defined("name"), is_hi()]), one_of(&["hi"])),
        ),
        (
            "when(kind == hi or kind == bye, defined)",
            when(Predicate::Or(vec![is_hi(), pred_eq("kind", "bye")]), defined()),
        ),
        (
            "when(kind == hi or name == x, absent)",
            when(Predicate::Or(vec![is_hi(), pred_eq("name", "x")]), absent()),
        ),
        ("when(name == hi, absent)", when(pred_eq("name", "hi"), absent())),
        (
            "when(kind == hi, when(defined(name), one_of(hi)))",
            when(is_hi(), when(pred_defined("name"), one_of(&["hi"]))),
        ),
        (
            "all(when(kind == hi, defined), when(kind == bye, absent))",
            all(vec![when(is_hi(), defined()), when(pred_eq("kind", "bye"), absent())]),
        ),
        (
            "any(when(kind == hi, defined), absent)",
            any(vec![when(is_hi(), defined()), absent()]),
        ),
        // data words
        ("is(string)", is(Kind::String)),
        ("is(number)", is(Kind::Number)),
        ("in(hi, 5)", one_of_atoms(vec!["hi".into(), conformance_lang::Atom::Num(5.0)])),
        ("length(min 2)", length(Some(2), None)),
        ("length(max 2)", length(None, Some(2))),
        ("any(is(string), absent)", any(vec![is(Kind::String), absent()])),
        ("any(all(is(string), length(max 2)), is(null))", any(vec![all(vec![is(Kind::String), length(None, Some(2))]), is(Kind::Null)])),
        ("when(kind == hi, length(min 3))", when(is_hi(), length(Some(3), None))),
        ("each(is(string))", each(is(Kind::String))),
        ("eq_field(kind)", eq_field("kind")),
        ("when(kind == hi, eq_field(kind))", when(is_hi(), eq_field("kind"))),
        ("any(eq_field(kind), absent)", any(vec![eq_field("kind"), absent()])),
        ("le_field(kind)", conformance_lang::le_field("kind")),
        ("when(defined(kind), lt_field(kind))", when(pred_defined("kind"), conformance_lang::lt_field("kind"))),
    ]
}

/// Every real value a box of each field could hold, as exact photos.
fn open(kind_box: &[Real], name_box: &[Real]) -> Vec<ValueCtx> {
    let mut out = Vec::new();
    for kind in kind_box {
        for name in name_box {
            out.push(exact(exact(ValueCtx::default(), "kind", *kind), "name", *name));
        }
    }
    out
}

#[test]
fn an_exact_photo_always_gets_a_verdict() {
    let everything: Vec<Real> = STRINGS.iter().map(|s| Some(*s)).chain([None]).collect();
    for (name, rule) in rules() {
        for ctx in open(&everything, &everything) {
            assert_ne!(
                answer(&rule, &ctx),
                Answer::CannotTell,
                "{name} on {:?}: nothing is unknown here, so there is nothing to be unsure of",
                ctx.values
            );
        }
    }
}

#[test]
fn eval_keeps_both_duties_on_every_photo() {
    let mut broken = Vec::new();
    let mut checked = 0;
    let mut decided = 0;
    for (name, rule) in rules() {
        for kind in Label::every() {
            for label in Label::every() {
                let photo = label.write(kind.write(ValueCtx::default(), "kind"), "name");
                let said = answer(&rule, &photo);
                checked += 1;
                if said == Answer::CannotTell {
                    continue;
                }
                decided += 1;
                // One list of real answers per path of the photo.
                let mut paths = Vec::new();
                for kind_box in kind.boxes() {
                    for name_box in label.boxes() {
                        let real: Vec<Answer> =
                            open(&kind_box, &name_box).iter().map(|ctx| answer(&rule, ctx)).collect();
                        paths.push(real);
                    }
                }
                let kept = match said {
                    // Pass: everything the photo could be is legal — on every path.
                    Answer::Pass => paths.iter().flatten().all(|a| *a == Answer::Pass),
                    // Fail: on some path that really happens, nothing it could be is legal.
                    Answer::Fail => paths.iter().any(|real| real.iter().all(|a| *a == Answer::Fail)),
                    Answer::CannotTell => unreachable!(),
                };
                if !kept {
                    broken.push(format!("{name}\n      kind: {kind:?}, name: {label:?} → said {said:?}, but the box holds {paths:?}"));
                }
            }
        }
    }
    assert!(
        broken.is_empty(),
        "{} of {checked} photos break a duty:\n  {}",
        broken.len(),
        broken.join("\n  ")
    );
    // The check is not empty: most photos do get a verdict to hold to account.
    assert!(decided * 2 > checked, "only {decided} of {checked} photos were decided");
    println!("{} rules × 100 photos = {checked} checked, {decided} decided, none breaks a duty", rules().len());
}

/// The label that says least. A photo with a hole in it is never *more* sure
/// than the same photo with the hole filled in.
#[test]
fn knowing_more_never_flips_a_verdict() {
    for (name, rule) in rules() {
        for kind in Label::every() {
            for label in Label::every() {
                let blurred = label.write(kind.write(ValueCtx::default(), "kind"), "name");
                let said = answer(&rule, &blurred);
                if said == Answer::CannotTell || matches!(kind, Label::OneOf(_)) || matches!(label, Label::OneOf(_)) {
                    continue; // a OneOf is several paths, not one blurred value
                }
                for kind_box in kind.boxes() {
                    for name_box in label.boxes() {
                        for sharp in open(&kind_box, &name_box) {
                            assert_eq!(
                                answer(&rule, &sharp),
                                said,
                                "{name}: {:?} said {said:?}, and learning it is {:?} changed the answer",
                                blurred.values,
                                sharp.values
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_list_and_a_record_are_not_in_the_box_of_a_scalar_label() {
    // Sanity for the labels this test does not enumerate: they are their own
    // shapes, and `shape` tells them apart without a guess.
    let ctx = ValueCtx::default().seen("name", AbsVal::Array(vec![AbsVal::known("hi")]));
    assert_eq!(answer(&shape(Form::Array), &ctx), Answer::Pass);
    assert_eq!(answer(&shape(Form::Scalar), &ctx), Answer::Fail);
}

/// The same two duties, read **through a record**: the condition sits at
/// `pre.kind` inside a seated part, and the scored slot is a member too
/// (`pre.name`). γ of a missing member depends on how the record was seen —
/// an observed `Record` without it could hold anything; a `Whole` without it
/// surely lacks it. Every box is opened against exact `Whole` photos.
#[test]
fn duties_hold_through_a_joined_record() {
    let is_hi = || pred_eq("pre.kind", "hi");
    let rules: Vec<(&str, Invariant)> = vec![
        ("one_of(hi, bye)", one_of(&["hi", "bye"])),
        ("defined", defined()),
        ("absent", absent()),
        ("when(pre.kind == hi, defined)", when(is_hi(), defined())),
        ("when(pre.kind == hi, absent)", when(is_hi(), absent())),
        ("when(not pre.kind == hi, absent)", when(pred_not(is_hi()), absent())),
        (
            "when(pre.kind in [hi, bye], one_of(x))",
            when(pred_in("pre.kind", &["hi", "bye"]), one_of(&["x"])),
        ),
        (
            "when(defined(pre.kind), defined)",
            when(pred_defined("pre.kind"), defined()),
        ),
        ("eq_field(pre.kind)", eq_field("pre.kind")),
    ];
    // One member as a label, or no member at all.
    let member = |label: &Label| -> Option<AbsVal> {
        let mut ctx = label.write(ValueCtx::default(), "m");
        ctx.values.remove("m")
    };
    // γ of one member, which reads how the record was seen.
    let member_boxes = |label: &Label, whole: bool| -> Vec<Vec<Real>> {
        match label {
            Label::NoKey if whole => vec![vec![None]],
            other => other.boxes(),
        }
    };
    let scored = |rule: &Invariant, ctx: &ValueCtx| -> Answer {
        let schema = Schema {
            name: "Txn".into(),
            width: None,
            fields: vec![Field {
                name: "pre.name".into(),
                locator: Locator::Path("pre.name".into()),
                invariants: vec![rule.clone()],
                wire: None,
            }],
            rest: None,
            rewrites: vec![],
        };
        let report = eval_schema(&schema, ctx, None);
        if report.fails().next().is_some() {
            Answer::Fail
        } else if report.findings.iter().any(|f| f.kind == FindingKind::Undecidable) {
            Answer::CannotTell
        } else {
            Answer::Pass
        }
    };
    // Exact ground truth is always a whole record.
    let exact_pre = |kind: Real, name: Real| -> ValueCtx {
        let mut m = std::collections::BTreeMap::new();
        if let Some(s) = kind {
            m.insert("kind".to_string(), AbsVal::known(s));
        }
        if let Some(s) = name {
            m.insert("name".to_string(), AbsVal::known(s));
        }
        ValueCtx::default().seen("pre", AbsVal::Whole(m))
    };

    let mut broken = Vec::new();
    let mut checked = 0;
    let mut decided = 0;
    for whole in [false, true] {
        for (name, rule) in &rules {
            for kind in Label::every() {
                for label in Label::every() {
                    let mut m = std::collections::BTreeMap::new();
                    if let Some(v) = member(&kind) {
                        m.insert("kind".to_string(), v);
                    }
                    if let Some(v) = member(&label) {
                        m.insert("name".to_string(), v);
                    }
                    let seat = if whole { AbsVal::Whole(m) } else { AbsVal::Record(m) };
                    let photo = ValueCtx::default().seen("pre", seat);
                    let said = scored(rule, &photo);
                    checked += 1;
                    if said == Answer::CannotTell {
                        continue;
                    }
                    decided += 1;
                    let mut paths = Vec::new();
                    for kind_box in member_boxes(&kind, whole) {
                        for name_box in member_boxes(&label, whole) {
                            let mut real = Vec::new();
                            for k in &kind_box {
                                for n in &name_box {
                                    real.push(scored(rule, &exact_pre(*k, *n)));
                                }
                            }
                            paths.push(real);
                        }
                    }
                    let kept = match said {
                        Answer::Pass => paths.iter().flatten().all(|a| *a == Answer::Pass),
                        Answer::Fail => paths.iter().any(|real| real.iter().all(|a| *a == Answer::Fail)),
                        Answer::CannotTell => unreachable!(),
                    };
                    if !kept {
                        broken.push(format!(
                            "{name} (whole: {whole})\n      pre.kind: {kind:?}, pre.name: {label:?} → said {said:?}, but the box holds {paths:?}"
                        ));
                    }
                }
            }
        }
    }
    assert!(
        broken.is_empty(),
        "{} of {checked} photos break a duty through a record:\n  {}",
        broken.len(),
        broken.join("\n  ")
    );
    assert!(decided * 3 > checked, "only {decided} of {checked} were decided");
    println!("through a record: {checked} checked, {decided} decided, none breaks a duty");
}
