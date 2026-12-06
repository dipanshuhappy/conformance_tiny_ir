//! Abstract values at a site — Known / OneOf / Array / Record / Whole / Absent / Unknown.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// One scalar, as it is stored. `5` and `"5"` are different values.
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(untagged)
)]
#[derive(Clone, PartialEq)]
pub enum Atom {
    Str(String),
    Num(f64),
    Bool(bool),
    Null,
}

impl From<String> for Atom {
    fn from(s: String) -> Self {
        Atom::Str(s)
    }
}

impl From<&str> for Atom {
    fn from(s: &str) -> Self {
        Atom::Str(s.into())
    }
}

impl Atom {
    /// This atom is the string `s`. A number is never the string that spells it.
    pub fn is_str(&self, s: &str) -> bool {
        matches!(self, Atom::Str(x) if x == s)
    }
}

impl fmt::Debug for Atom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Atom::Str(s) => write!(f, "{s:?}"),
            Atom::Num(n) => write!(f, "{n}"),
            Atom::Bool(b) => write!(f, "{b}"),
            Atom::Null => write!(f, "null"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum AbsVal {
    Known(Atom),
    OneOf(BTreeSet<String>),
    /// Observed a sequence (`vec![…]` / `Multiple`), with children.
    Array(Vec<AbsVal>),
    /// Observed a struct (`ErrorMessage { … }`). Names are the inner Schema
    /// fields. A name that is not here is **unobserved**.
    Record(BTreeMap<String, AbsVal>),
    /// A record seen **whole** — the value itself was in hand, not a walk over
    /// the code that builds it. A name that is not here is **Absent**.
    Whole(BTreeMap<String, AbsVal>),
    /// Explicitly missing (None / not emitted).
    Absent,
    /// Dynamic — compile-time check cannot decide.
    Unknown,
}

impl AbsVal {
    pub fn known(s: impl Into<String>) -> Self {
        AbsVal::Known(Atom::Str(s.into()))
    }

    pub fn num(n: f64) -> Self {
        AbsVal::Known(Atom::Num(n))
    }

    pub fn bool(b: bool) -> Self {
        AbsVal::Known(Atom::Bool(b))
    }
}

/// A Known value, all the way down: no Unknown, no unobserved name. This is
/// what a validator can be handed.
#[derive(Clone, PartialEq)]
pub enum Value {
    Atom(Atom),
    List(Vec<Value>),
    Record(BTreeMap<String, Value>),
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Atom(a) => write!(f, "{a:?}"),
            Value::List(xs) => f.debug_list().entries(xs).finish(),
            Value::Record(m) => f.debug_map().entries(m).finish(),
        }
    }
}

impl Value {
    /// A member of a record. `None`: not a record, or the name is absent.
    pub fn get(&self, name: &str) -> Option<&Value> {
        match self {
            Value::Record(m) => m.get(name),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Atom(Atom::Str(s)) => Some(s),
            _ => None,
        }
    }

    pub fn as_num(&self) -> Option<f64> {
        match self {
            Value::Atom(Atom::Num(n)) => Some(*n),
            _ => None,
        }
    }

    /// The photo as a value — when it is one. A photo with a hole in it is not
    /// a value, and that is Undecidable: a validator run on part of a record
    /// would Fail what was merely not seen.
    pub(crate) fn of(val: &AbsVal) -> Result<Value, String> {
        Ok(match val {
            AbsVal::Known(a) => Value::Atom(a.clone()),
            AbsVal::Array(xs) => Value::List(xs.iter().map(Value::of).collect::<Result<_, _>>()?),
            AbsVal::Whole(m) => Value::Record(
                m.iter()
                    .filter(|(_, v)| **v != AbsVal::Absent)
                    .map(|(k, v)| Ok((k.clone(), Value::of(v)?)))
                    .collect::<Result<_, String>>()?,
            ),
            AbsVal::Record(_) => return Err("record was not observed whole".into()),
            AbsVal::Absent => return Err("an absent list element is not a value".into()),
            AbsVal::Unknown => return Err("value Unknown".into()),
            AbsVal::OneOf(_) => return Err("OneOf, not a single value".into()),
        })
    }
}

/// `apply` could not read this photo as `A`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyErr {
    Fail(String),
    Undecidable(String),
}

/// `Pass | Fail | Undecidable`. A refine is `a → Score`; `bool` is only sugar
/// for the arms that cannot be Undecidable.
pub type Score = Result<(), ApplyErr>;

pub fn pass() -> Score {
    Ok(())
}

pub fn fail(why: impl Into<String>) -> Score {
    Err(ApplyErr::Fail(why.into()))
}

/// The refine itself could not decide — *not* a Fail. A host we cannot reach
/// is the same fact as a photo we cannot read.
pub fn undecidable(why: impl Into<String>) -> Score {
    Err(ApplyErr::Undecidable(why.into()))
}

/// How `AbsVal` becomes `A`. Lift picks `A`; `refine(|x|)` is `Fn(&A::Arg)`.
///
/// `str` / `f64` / `bool` read one scalar, and each scalar of a list. [`Atom`]
/// reads exactly one scalar of any kind — a list of them is not one. [`Value`]
/// reads the whole photo at once — a list is one value, not each of its items.
pub trait Photo: Sized + 'static {
    type Arg: ?Sized + Send + Sync + std::fmt::Debug + 'static;
    fn apply(val: &AbsVal, check: impl Fn(&Self::Arg) -> Score) -> Score;
}

/// The `x` in `refine(|x|)`. rustc types this from the closure; lift maps field → this.
pub trait PhotoArg: Send + Sync + 'static {
    type Photo: Photo<Arg = Self>;
}

impl PhotoArg for str {
    type Photo = String;
}

impl PhotoArg for f64 {
    type Photo = f64;
}

impl PhotoArg for bool {
    type Photo = bool;
}

impl PhotoArg for Value {
    type Photo = Value;
}

impl PhotoArg for Atom {
    type Photo = Atom;
}

impl Photo for Atom {
    type Arg = Atom;
    fn apply(val: &AbsVal, check: impl Fn(&Atom) -> Score) -> Score {
        match val {
            AbsVal::Known(atom) => check(atom),
            AbsVal::Unknown => Err(ApplyErr::Undecidable("value Unknown".into())),
            AbsVal::Absent => Err(ApplyErr::Fail("is absent".into())),
            AbsVal::Array(_) => Err(ApplyErr::Fail("is a list, not one value".into())),
            AbsVal::Record(_) | AbsVal::Whole(_) => Err(ApplyErr::Fail("is a record".into())),
            AbsVal::OneOf(_) => Err(ApplyErr::Undecidable("OneOf, not a single value".into())),
        }
    }
}

impl Photo for String {
    type Arg = str;
    fn apply(val: &AbsVal, check: impl Fn(&str) -> Score) -> Score {
        let pick = |a: &Atom| match a {
            Atom::Str(s) => check(s),
            other => Err(ApplyErr::Fail(format!("= {other:?}, not a string"))),
        };
        each_atom(val, &pick)
    }
}

impl Photo for f64 {
    type Arg = f64;
    fn apply(val: &AbsVal, check: impl Fn(&f64) -> Score) -> Score {
        let pick = |a: &Atom| match a {
            Atom::Num(n) => check(n),
            other => Err(ApplyErr::Fail(format!("= {other:?}, not a number"))),
        };
        each_atom(val, &pick)
    }
}

impl Photo for bool {
    type Arg = bool;
    fn apply(val: &AbsVal, check: impl Fn(&bool) -> Score) -> Score {
        let pick = |a: &Atom| match a {
            Atom::Bool(b) => check(b),
            other => Err(ApplyErr::Fail(format!("= {other:?}, not a boolean"))),
        };
        each_atom(val, &pick)
    }
}

impl Photo for Value {
    type Arg = Value;
    fn apply(val: &AbsVal, check: impl Fn(&Value) -> Score) -> Score {
        if *val == AbsVal::Absent {
            return Err(ApplyErr::Fail("is absent".into()));
        }
        match Value::of(val) {
            Ok(v) => check(&v),
            Err(why) => Err(ApplyErr::Undecidable(why)),
        }
    }
}

/// One scalar, or each scalar of a list. A Known-illegal item is a Fail even
/// when another item is Unknown.
fn each_atom(val: &AbsVal, check: &dyn Fn(&Atom) -> Score) -> Score {
    match val {
        AbsVal::Known(a) => check(a),
        AbsVal::Unknown => Err(ApplyErr::Undecidable("value Unknown".into())),
        AbsVal::Absent => Err(ApplyErr::Fail("is absent".into())),
        AbsVal::Record(_) | AbsVal::Whole(_) => Err(ApplyErr::Fail("is a record".into())),
        AbsVal::OneOf(_) => Err(ApplyErr::Undecidable("OneOf, not a single value".into())),
        AbsVal::Array(xs) => {
            let mut und = None;
            for x in xs {
                match each_atom(x, check) {
                    Ok(()) => {}
                    Err(e @ ApplyErr::Fail(_)) => return Err(e),
                    Err(e) => und = Some(e),
                }
            }
            match und {
                Some(e) => Err(e),
                None => Ok(()),
            }
        }
    }
}
