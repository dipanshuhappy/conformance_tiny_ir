//! Photo values — `Slot` and `Partial`, ordered by what is known.
//!
//! ```text
//! Slot (is anything here?)
//!   Unseen { except }   not looked at yet — anything not in `except`, including Absent
//!   Absent              looked: nothing here
//!   Present(Partial)    looked: something here
//!
//! Partial (what is here?)
//!   Unseen { except }   here, value not seen — any value not in `except`, never Absent
//!   Scalar(Atom)        "hi", 5, true, null
//!   List([Slot])        a list, item by item
//!   Object { fields, others: Unseen | Absent }
//!                       a record: `others: Unseen` is open; `others: Absent` is closed
//! ```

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

/// What a name not listed in an [`Object`] means.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Others {
    /// An observation: a missing name was not looked at (`Slot::Unseen`).
    #[default]
    Unseen,
    /// Seen whole: a missing name is surely `Slot::Absent`.
    Absent,
}

/// A record with named slots, either open (`Others::Unseen`) or closed (`Others::Absent`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Object {
    pub fields: BTreeMap<String, Slot>,
    pub others: Others,
}

impl Object {
    pub fn open() -> Self {
        Self {
            fields: BTreeMap::new(),
            others: Others::Unseen,
        }
    }

    pub fn closed() -> Self {
        Self {
            fields: BTreeMap::new(),
            others: Others::Absent,
        }
    }

    pub fn with_fields(fields: BTreeMap<String, Slot>, others: Others) -> Self {
        Self { fields, others }
    }

    /// Look up `field`: a missing key is `Slot::Unseen` on an open object and
    /// `Slot::Absent` on a closed one.
    pub fn read(&self, field: &str) -> &Slot {
        static UNSEEN: Slot = Slot::Unseen(BTreeSet::new());
        static ABSENT: Slot = Slot::Absent;
        match self.fields.get(field) {
            Some(s) => s,
            None => match self.others {
                Others::Unseen => &UNSEEN,
                Others::Absent => &ABSENT,
            },
        }
    }

    /// True if `other` knows at least as much as `self` (`self ⊑ other`).
    pub fn leq(&self, other: &Object) -> bool {
        if self.others > other.others {
            return false;
        }
        for k in self.fields.keys().chain(other.fields.keys()) {
            if !self.read(k).leq(other.read(k)) {
                return false;
            }
        }
        true
    }
}

/// What a present slot holds, possibly with holes inside.
#[derive(Debug, Clone, PartialEq)]
pub enum Partial {
    /// Present, but value not seen — any value not in `except`, never Absent.
    Unseen(BTreeSet<String>),
    Scalar(Atom),
    List(Vec<Slot>),
    Object(Object),
}

impl Partial {
    pub fn unseen() -> Self {
        Partial::Unseen(BTreeSet::new())
    }

    pub fn except(&self) -> Option<&BTreeSet<String>> {
        match self {
            Partial::Unseen(ex) => Some(ex),
            _ => None,
        }
    }

    /// True if `other` knows at least as much as `self` (`self ⊑ other`).
    pub fn leq(&self, other: &Partial) -> bool {
        match (self, other) {
            (Partial::Unseen(a), Partial::Unseen(b)) => a.is_subset(b),
            (Partial::Unseen(a), Partial::Scalar(Atom::Str(s))) => !a.contains(s),
            (Partial::Unseen(_), Partial::Scalar(_) | Partial::List(_) | Partial::Object(_)) => {
                true
            }
            (Partial::Scalar(a), Partial::Scalar(b)) => a == b,
            (Partial::List(xs), Partial::List(ys)) => {
                xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| x.leq(y))
            }
            (Partial::Object(a), Partial::Object(b)) => a.leq(b),
            _ => false,
        }
    }
}

/// What a slot holds: unseen, absent, or present.
#[derive(Debug, Clone, PartialEq)]
pub enum Slot {
    /// Not looked at yet — anything not in `except`, including Absent.
    Unseen(BTreeSet<String>),
    /// Looked: nothing is here.
    Absent,
    /// Looked: something is here.
    Present(Partial),
}

impl Slot {
    pub fn unseen() -> Self {
        Slot::Unseen(BTreeSet::new())
    }

    pub fn unseen_except(except: BTreeSet<String>) -> Self {
        Slot::Unseen(except)
    }

    /// Something is here, value not seen (`Present(Partial::Unseen)`).
    pub fn unknown() -> Self {
        Slot::Present(Partial::unseen())
    }

    pub fn known(s: impl Into<String>) -> Self {
        Slot::Present(Partial::Scalar(Atom::Str(s.into())))
    }

    pub fn num(n: f64) -> Self {
        Slot::Present(Partial::Scalar(Atom::Num(n)))
    }

    pub fn bool(b: bool) -> Self {
        Slot::Present(Partial::Scalar(Atom::Bool(b)))
    }

    pub fn null() -> Self {
        Slot::Present(Partial::Scalar(Atom::Null))
    }

    pub fn scalar(a: Atom) -> Self {
        Slot::Present(Partial::Scalar(a))
    }

    pub fn list(xs: Vec<Slot>) -> Self {
        Slot::Present(Partial::List(xs))
    }

    pub fn object(fields: BTreeMap<String, Slot>) -> Self {
        Slot::Present(Partial::Object(Object::with_fields(fields, Others::Unseen)))
    }

    pub fn whole(fields: BTreeMap<String, Slot>) -> Self {
        Slot::Present(Partial::Object(Object::with_fields(fields, Others::Absent)))
    }

    pub fn is_unseen_empty(&self) -> bool {
        matches!(self, Slot::Unseen(ex) if ex.is_empty())
    }

    pub fn except(&self) -> Option<&BTreeSet<String>> {
        match self {
            Slot::Unseen(ex) => Some(ex),
            Slot::Present(p) => p.except(),
            Slot::Absent => None,
        }
    }

    /// True if `other` knows at least as much as `self` (`self ⊑ other`).
    pub fn leq(&self, other: &Slot) -> bool {
        match (self, other) {
            (Slot::Unseen(a), Slot::Unseen(b)) => a.is_subset(b),
            (Slot::Unseen(_), Slot::Absent) => true,
            (Slot::Unseen(a), Slot::Present(p)) => Partial::Unseen(a.clone()).leq(p),
            (Slot::Absent, Slot::Absent) => true,
            (Slot::Present(a), Slot::Present(b)) => a.leq(b),
            _ => false,
        }
    }
}

/// A Known value, all the way down: no `Unseen`, no open `Object`. This is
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

    /// The slot as a complete value — when it is one. A slot with any `Unseen`
    /// inside is not a value, and that is Undecidable: a validator run on part
    /// of an object would Fail what was merely not seen.
    pub(crate) fn of(slot: &Slot) -> Result<Value, String> {
        match slot {
            Slot::Present(p) => Self::of_partial(p),
            Slot::Absent => Err("an absent list element is not a value".into()),
            Slot::Unseen(_) => Err("value unseen".into()),
        }
    }

    pub(crate) fn of_partial(val: &Partial) -> Result<Value, String> {
        Ok(match val {
            Partial::Scalar(a) => Value::Atom(a.clone()),
            Partial::List(xs) => {
                Value::List(xs.iter().map(Value::of).collect::<Result<_, _>>()?)
            }
            Partial::Object(obj) => match obj.others {
                Others::Unseen => return Err("object was not observed whole".into()),
                Others::Absent => Value::Record(
                    obj.fields
                        .iter()
                        .filter(|(_, v)| **v != Slot::Absent)
                        .map(|(k, v)| Ok((k.clone(), Value::of(v)?)))
                        .collect::<Result<_, String>>()?,
                ),
            },
            Partial::Unseen(_) => return Err("value unseen".into()),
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

/// How [`Slot`] becomes `A`. Lift picks `A`; `refine(|x|)` is `Fn(&A::Arg)`.
///
/// `str` / `f64` / `bool` read one scalar, and each scalar of a list. [`Atom`]
/// reads exactly one scalar of any kind — a list of them is not one. [`Value`]
/// reads the whole photo at once — a list is one value, not each of its items.
pub trait Photo: Sized + 'static {
    type Arg: ?Sized + Send + Sync + std::fmt::Debug + 'static;
    fn apply(slot: &Slot, check: impl Fn(&Self::Arg) -> Score) -> Score;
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
    fn apply(slot: &Slot, check: impl Fn(&Atom) -> Score) -> Score {
        match slot {
            Slot::Present(Partial::Scalar(atom)) => check(atom),
            Slot::Unseen(_) | Slot::Present(Partial::Unseen(_)) => {
                Err(ApplyErr::Undecidable("value unseen".into()))
            }
            Slot::Absent => Err(ApplyErr::Fail("is absent".into())),
            Slot::Present(Partial::List(_)) => {
                Err(ApplyErr::Fail("is a list, not one value".into()))
            }
            Slot::Present(Partial::Object(_)) => Err(ApplyErr::Fail("is a record".into())),
        }
    }
}

impl Photo for String {
    type Arg = str;
    fn apply(slot: &Slot, check: impl Fn(&str) -> Score) -> Score {
        let pick = |a: &Atom| match a {
            Atom::Str(s) => check(s),
            other => Err(ApplyErr::Fail(format!("= {other:?}, not a string"))),
        };
        each_atom(slot, &pick)
    }
}

impl Photo for f64 {
    type Arg = f64;
    fn apply(slot: &Slot, check: impl Fn(&f64) -> Score) -> Score {
        let pick = |a: &Atom| match a {
            Atom::Num(n) => check(n),
            other => Err(ApplyErr::Fail(format!("= {other:?}, not a number"))),
        };
        each_atom(slot, &pick)
    }
}

impl Photo for bool {
    type Arg = bool;
    fn apply(slot: &Slot, check: impl Fn(&bool) -> Score) -> Score {
        let pick = |a: &Atom| match a {
            Atom::Bool(b) => check(b),
            other => Err(ApplyErr::Fail(format!("= {other:?}, not a boolean"))),
        };
        each_atom(slot, &pick)
    }
}

impl Photo for Value {
    type Arg = Value;
    fn apply(slot: &Slot, check: impl Fn(&Value) -> Score) -> Score {
        if *slot == Slot::Absent {
            return Err(ApplyErr::Fail("is absent".into()));
        }
        match Value::of(slot) {
            Ok(v) => check(&v),
            Err(why) => Err(ApplyErr::Undecidable(why)),
        }
    }
}

/// One scalar, or each scalar of a list. A Known-illegal item is a Fail even
/// when another item is unseen.
fn each_atom(slot: &Slot, check: &dyn Fn(&Atom) -> Score) -> Score {
    match slot {
        Slot::Present(Partial::Scalar(a)) => check(a),
        Slot::Unseen(_) | Slot::Present(Partial::Unseen(_)) => {
            Err(ApplyErr::Undecidable("value unseen".into()))
        }
        Slot::Absent => Err(ApplyErr::Fail("is absent".into())),
        Slot::Present(Partial::Object(_)) => Err(ApplyErr::Fail("is a record".into())),
        Slot::Present(Partial::List(xs)) => {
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
