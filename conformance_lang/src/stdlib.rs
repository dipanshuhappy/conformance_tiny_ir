//! Stdlib invariants — not new primitives.

use crate::absval::{fail, pass, undecidable, Atom, Partial, Slot};
use crate::ir::{CmpOp, Form, Invariant, Kind, Predicate, Range, Refine, Rewrite, Schema};

pub fn one_of(values: &[&str]) -> Invariant {
    Invariant::OneOf(values.iter().map(|s| (*s).to_string()).collect())
}

pub fn defined() -> Invariant {
    Invariant::Defined
}

pub fn absent() -> Invariant {
    Invariant::Absent
}

/// `I || None` — Option sugar. `enum_` stays `one_of`. Erase happens here (Schema).
pub fn or_absent(inv: impl Into<Invariant>) -> Invariant {
    Invariant::Any(vec![inv.into(), Invariant::Absent])
}

/// `Refine a → Refine a → Refine a` (And).
pub fn all<A: ?Sized>(a: Refine<A>, b: Refine<A>) -> Refine<A> {
    Refine::pack(Invariant::All(vec![a.into(), b.into()]))
}

/// `Refine str`. rustc cannot infer a generic `a` from `|x|`; this is that inhabitant.
pub fn refine(check: impl Fn(&str) -> bool + Send + Sync + 'static) -> Refine<str> {
    refine_on::<str>(check)
}

/// Full-string regular-expression sugar for `Refine str`.
///
/// The pattern is compiled once when the Schema is built. It is wrapped in
/// `\A(?:...)\z`, so callers cannot accidentally request a substring match.
pub fn matches(pattern: &str) -> Result<Refine<str>, regex::Error> {
    let pattern = format!(r"\A(?:{pattern})\z");
    let regex = regex::Regex::new(&pattern)?;
    Ok(refine(move |value| regex.is_match(value)))
}

/// `Refine str` that may answer Undecidable — the law's `a → Score`.
pub fn refine_score(
    check: impl Fn(&str) -> crate::absval::Score + Send + Sync + 'static,
) -> Refine<str> {
    Refine::pack(Invariant::Refine(crate::ir::RefineFn::from_score::<String>(
        check,
    )))
}

/// `refine_score` when the caller names `a` — a host handed the whole value.
pub fn refine_score_on<A: crate::absval::PhotoArg + ?Sized>(
    check: impl Fn(&A) -> crate::absval::Score + Send + Sync + 'static,
) -> Refine<A> {
    Refine::pack(Invariant::Refine(crate::ir::RefineFn::from_score::<A::Photo>(
        check,
    )))
}

/// Exactly one scalar, of this kind. A data word, like `matches`: it is written
/// as data and built into a refine.
pub fn is(kind: Kind) -> Invariant {
    // The largest whole number a JS number holds exactly: 2^53 - 1.
    const MAX_SAFE: f64 = 9_007_199_254_740_991.0;
    refine_score_on::<Atom>(move |atom| {
        let holds = match (kind, atom) {
            (Kind::String, Atom::Str(_))
            | (Kind::Number, Atom::Num(_))
            | (Kind::Boolean, Atom::Bool(_))
            | (Kind::Null, Atom::Null) => true,
            (Kind::Integer, Atom::Num(n)) => n.fract() == 0.0 && n.abs() <= MAX_SAFE,
            _ => false,
        };
        match holds {
            true => pass(),
            false => fail(format!("= {atom:?}, not {kind:?}")),
        }
    })
    .into()
}

/// Exactly one scalar, equal to one of these. `one_of` for values that are not
/// all strings.
pub fn one_of_atoms(values: Vec<Atom>) -> Invariant {
    refine_score_on::<Atom>(move |atom| match values.contains(atom) {
        true => pass(),
        false => fail(format!("= {atom:?} not in {values:?}")),
    })
    .into()
}

/// One number, inside these bounds.
pub fn range(bounds: Range) -> Invariant {
    refine_score_on::<Atom>(move |atom| {
        let Atom::Num(n) = atom else {
            return fail(format!("= {atom:?}, not a number"));
        };
        let outside = bounds.gt.is_some_and(|x| *n <= x)
            || bounds.ge.is_some_and(|x| *n < x)
            || bounds.lt.is_some_and(|x| *n >= x)
            || bounds.le.is_some_and(|x| *n > x);
        match outside {
            true => fail(format!("= {n}, not {bounds}")),
            false => pass(),
        }
    })
    .into()
}

/// `multiple_of` was asked for a step it cannot hold to.
#[derive(Debug, thiserror::Error)]
#[error("multipleOf({0}) is not a whole, non-zero step")]
pub struct BadStep(pub f64);

/// One number that is a whole number of `step`s. Only for a whole step: with
/// 0.1, "is 0.3 three steps" has no exact answer in floating point, and this
/// rule does not guess.
pub fn multiple_of(step: f64) -> Result<Invariant, BadStep> {
    if step == 0.0 || step.fract() != 0.0 || !step.is_finite() {
        return Err(BadStep(step));
    }
    Ok(refine_score_on::<Atom>(move |atom| match atom {
        Atom::Num(n) if n.fract() == 0.0 && n % step == 0.0 => pass(),
        Atom::Num(n) => fail(format!("= {n}, not a multiple of {step}")),
        other => fail(format!("= {other:?}, not a number")),
    })
    .into())
}

/// The length of a string, in code points, or of a list, in items.
pub fn length(min: Option<usize>, max: Option<usize>) -> Invariant {
    Invariant::Refine(crate::ir::RefineFn::on_label(move |slot| {
        // How long a list is does not depend on what its items are.
        let n = match slot {
            Slot::Present(Partial::Scalar(Atom::Str(s))) => s.chars().count(),
            Slot::Present(Partial::List(items)) => items.len(),
            Slot::Present(Partial::Scalar(other)) => {
                return fail(format!("= {other:?}, which has no length"))
            }
            Slot::Present(Partial::Object(_)) => return fail("is a record, which has no length"),
            Slot::Absent => return fail("is absent"),
            Slot::Unseen(_) | Slot::Present(Partial::Unseen(_)) => {
                return undecidable("value unseen")
            }
        };
        if min.is_some_and(|m| n < m) {
            fail(format!("has length {n}, under {}", min.unwrap_or(0)))
        } else if max.is_some_and(|m| n > m) {
            fail(format!("has length {n}, over {}", max.unwrap_or(0)))
        } else {
            pass()
        }
    }))
}

/// A list, and `rule` on every item of it.
pub fn each(rule: impl Into<Invariant>) -> Invariant {
    each_from(0, rule)
}

/// A list, and `rule` on every item from place `from` on.
pub fn each_from(from: usize, rule: impl Into<Invariant>) -> Invariant {
    Invariant::Each {
        from,
        rule: Box::new(rule.into()),
    }
}

/// This slot equals the photo's value at `other` — a dotted path. Pass only
/// when every real pair is equal; one unequal pair on a real path is a Fail;
/// Absent equals Absent; a hole on either side is Undecidable.
pub fn eq_field(other: &str) -> Invariant {
    Invariant::CmpField(CmpOp::Eq, other.into())
}

/// This slot ≤ the photo's number at `other`. Order is about numbers: a Known
/// side that is not a number — a string, a boolean, nothing at all — has no
/// place in an order, and Fails.
pub fn le_field(other: &str) -> Invariant {
    Invariant::CmpField(CmpOp::Le, other.into())
}

/// This slot < the photo's number at `other`.
pub fn lt_field(other: &str) -> Invariant {
    Invariant::CmpField(CmpOp::Lt, other.into())
}

/// This slot ≥ the photo's number at `other`.
pub fn ge_field(other: &str) -> Invariant {
    Invariant::CmpField(CmpOp::Ge, other.into())
}

/// This slot > the photo's number at `other`.
pub fn gt_field(other: &str) -> Invariant {
    Invariant::CmpField(CmpOp::Gt, other.into())
}

/// A list, and `rule` on the item at place `at` (from 0).
pub fn item(at: usize, rule: impl Into<Invariant>) -> Invariant {
    Invariant::Item(at, Box::new(rule.into()))
}

/// `Refine a` when lift / the caller names `a` (`refine_on::<f64>(|n| …)`).
pub fn refine_on<A: crate::absval::PhotoArg + ?Sized>(
    check: impl Fn(&A) -> bool + Send + Sync + 'static,
) -> Refine<A> {
    Refine::pack(Invariant::Refine(crate::ir::RefineFn::new::<A::Photo>(
        check,
    )))
}

pub fn unique() -> Invariant {
    Invariant::Unique
}

pub fn nested(schema: Schema) -> Invariant {
    Invariant::Nested(Box::new(schema))
}

pub fn shape(form: Form) -> Invariant {
    Invariant::Shape(form)
}

pub fn when(pred: Predicate, then: Invariant) -> Invariant {
    Invariant::When {
        pred,
        then: Box::new(then),
    }
}

pub fn at(pos: usize) -> Invariant {
    Invariant::At(pos)
}

pub fn width(n: usize) -> Invariant {
    Invariant::Width(n)
}

pub fn pred_eq(field: &str, lit: &str) -> Predicate {
    Predicate::Eq {
        field: field.into(),
        lit: lit.into(),
    }
}

pub fn pred_in(field: &str, lits: &[&str]) -> Predicate {
    Predicate::In {
        field: field.into(),
        lits: lits.iter().map(|s| (*s).to_string()).collect(),
    }
}

pub fn pred_not(pred: Predicate) -> Predicate {
    Predicate::Not(Box::new(pred))
}

pub fn pred_defined(field: &str) -> Predicate {
    Predicate::Defined {
        field: field.into(),
    }
}

pub fn rewrite(field: &str, pred: Predicate, then: Invariant) -> Rewrite {
    Rewrite {
        field: field.into(),
        pred,
        then,
    }
}
