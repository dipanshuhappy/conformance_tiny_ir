//! Core IR — Schema · Field · Invariant · Predicate · Compose · Eval.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use crate::absval::{ApplyErr, Object, Others, Partial, Photo, Score, Slot};

/// Type-erased `Refine a`. Typed at the call: `refine(|x|)`.
#[derive(Clone)]
pub struct RefineFn {
    apply: Arc<dyn Fn(&Slot) -> Score + Send + Sync>,
}

impl RefineFn {
    /// `bool` sugar: a check that is total on a Known value.
    pub fn new<A: Photo>(check: impl Fn(&A::Arg) -> bool + Send + Sync + 'static) -> Self {
        Self::from_score::<A>(move |x| {
            if check(x) {
                Ok(())
            } else {
                Err(ApplyErr::Fail(format!("= {x:?}")))
            }
        })
    }

    /// The law: `a → Score`. A refine that may be Undecidable of its own accord
    /// — a host-backed refine whose host is out of reach is the case.
    pub fn from_score<A: Photo>(
        check: impl Fn(&A::Arg) -> Score + Send + Sync + 'static,
    ) -> Self {
        Self {
            apply: Arc::new(move |slot| A::apply(slot, |x| check(x))),
        }
    }

    /// A refine that reads the slot itself. Only for a rule that knows what
    /// each slot stands for — `length` needs only *how many* items a list has,
    /// not what they are. Not for consumers: a refine that reads slots can
    /// break the two duties, so it stays in this crate.
    pub(crate) fn on_label(check: impl Fn(&Slot) -> Score + Send + Sync + 'static) -> Self {
        Self {
            apply: Arc::new(check),
        }
    }

    pub fn run(&self, slot: &Slot) -> Score {
        (self.apply)(slot)
    }
}

impl fmt::Debug for RefineFn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "refine")
    }
}

/// Typed `Refine a`. Erase to `Invariant` only at the Schema boundary.
#[derive(Clone)]
pub struct Refine<A: ?Sized> {
    inv: Invariant,
    _a: std::marker::PhantomData<A>,
}

impl<A: ?Sized> Refine<A> {
    pub(crate) fn pack(inv: Invariant) -> Self {
        Self {
            inv,
            _a: std::marker::PhantomData,
        }
    }
}

impl<A: ?Sized> From<Refine<A>> for Invariant {
    fn from(r: Refine<A>) -> Self {
        r.inv
    }
}

impl<A: ?Sized> fmt::Debug for Refine<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inv.fmt(f)
    }
}

/// Parent type under check (`Msg`, `E1`, …).
#[derive(Debug, Clone)]
pub struct Schema {
    pub name: String,
    /// Optional fixed-width record length.
    pub width: Option<usize>,
    pub fields: Vec<Field>,
    /// `#[when(P, rewrite I)]` — only these open pre/write. Empty = one photo.
    pub rewrites: Vec<Rewrite>,
    /// The rule for every name this Schema does **not** list. `None`: other
    /// names are nobody's business. `Some([absent])`: there are no others.
    pub rest: Option<Vec<Invariant>>,
}

/// `when(P, rewrite I)` at a field `=`.
///
/// `pred` reads **pre**. `then` reads **write** as `field`.
#[derive(Debug, Clone)]
pub struct Rewrite {
    pub field: String,
    pub pred: Predicate,
    pub then: Invariant,
}

/// Named slot inside a Schema.
#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub locator: Locator,
    pub invariants: Vec<Invariant>,
    /// Optional geometry declared on the field (also expressible as Properties).
    pub wire: Option<WireMeta>,
}

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct WireMeta {
    pub pos: Option<usize>,
    pub len: Option<usize>,
}

/// How to find the field on the value / wire.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub enum Locator {
    Path(String),
    Wire(String),
    Tag(String),
}

impl Locator {
    pub fn key(&self) -> &str {
        match self {
            Locator::Path(s) | Locator::Wire(s) | Locator::Tag(s) => s,
        }
    }
}

/// `(ctx, field) → Pass | Fail` — evaluated as data.
#[derive(Debug, Clone)]
pub enum Invariant {
    /// Value ∈ set (empty string counts as a value; use Defined separately).
    OneOf(Vec<String>),
    /// Field is present (Some / non-empty / emitted).
    Defined,
    /// Field is absent.
    Absent,
    /// Observed form (scalar string vs array).
    Shape(Form),
    /// List elements are pairwise distinct (`Known` strings).
    Unique,
    /// Domain `Refine a` (`refine(|x|)` / `#[refine(path)]`).
    Refine(RefineFn),
    /// Walk an inner Schema on a record photo (and each record in an array).
    Nested(Box<Schema>),
    /// A list, and this rule on every item from place `from` on — each item
    /// as its own slot.
    Each { from: usize, rule: Box<Invariant> },
    /// A list, and this rule on the item at one place. A place past the end
    /// of the list is Absent.
    Item(usize, Box<Invariant>),
    /// This slot compared to another place in the same photo, named by a
    /// dotted path. Both sides resolve alike: a flat key first (the longest
    /// that matches), then down through records. `Eq` compares values of any
    /// kind; the ordered ops are about numbers and nothing else.
    CmpField(CmpOp, String),
    /// Geometry: 1-based start.
    At(usize),
    /// Geometry: width in characters.
    Width(usize),
    /// Compose: if Predicate then Invariant else skip.
    When {
        pred: Predicate,
        then: Box<Invariant>,
    },
    /// Compose: all must Pass.
    All(Vec<Invariant>),
    /// Compose: any may Pass.
    Any(Vec<Invariant>),
    /// Compose: exactly one must Pass.
    One(Vec<Invariant>),
    /// A rule by its name. This is how a rule is used inside itself.
    Use(Rule),
}

/// A rule with a name, so that it can be used inside itself: a tree is a node
/// whose kids are trees. The name is made first and the body bound after, so
/// the body can mention the name.
#[derive(Clone)]
pub struct Rule {
    name: Arc<str>,
    body: Arc<std::sync::OnceLock<Invariant>>,
}

impl Rule {
    pub fn named(name: impl Into<String>) -> Self {
        Rule {
            name: name.into().into(),
            body: Arc::default(),
        }
    }

    /// Give the rule its body. It takes one; `false` if it already had one.
    pub fn bind(&self, body: Invariant) -> bool {
        self.body.set(body).is_ok()
    }

    /// This rule, as an invariant.
    pub fn used(&self) -> Invariant {
        Invariant::Use(self.clone())
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn body(&self) -> Option<&Invariant> {
        self.body.get()
    }
}

impl fmt::Debug for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The name only: the body may hold this rule again.
        write!(f, "use {}", self.name)
    }
}

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub enum Form {
    Scalar,
    Array,
    Record,
}

/// How one slot stands to another place. `Eq` is of values; the rest are of
/// numbers — order is a fact about numbers, and "11" < "3" as text is exactly
/// the wrong verdict the kinds law forbids.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub enum CmpOp {
    Eq,
    Le,
    Lt,
    Ge,
    Gt,
}

/// The kind of one scalar. An `Integer` is a number a JS number holds exactly.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub enum Kind {
    String,
    Number,
    Integer,
    Boolean,
    Null,
}

/// Bounds on a number. Each one is read as written; a bound that is not there
/// is no bound.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[cfg_attr(feature = "serde", serde(default, deny_unknown_fields))]
pub struct Range {
    pub gt: Option<f64>,
    pub ge: Option<f64>,
    pub lt: Option<f64>,
    pub le: Option<f64>,
}

impl fmt::Display for Range {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bounds: Vec<String> = [("> ", self.gt), (">= ", self.ge), ("< ", self.lt), ("<= ", self.le)]
            .into_iter()
            .filter_map(|(sign, bound)| Some(format!("{sign}{}", bound?)))
            .collect();
        write!(f, "{}", bounds.join(" and "))
    }
}

/// `ctx → Bool`
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub enum Predicate {
    Eq {
        field: String,
        lit: String,
    },
    In {
        field: String,
        lits: Vec<String>,
    },
    /// Field is present (not Absent). Unobserved is Undecidable.
    Defined {
        field: String,
    },
    And(Vec<Predicate>),
    Or(Vec<Predicate>),
    Not(Box<Predicate>),
}

/// Sugar name for Invariant composition helpers (All / Any / When live on Invariant).
#[derive(Debug, Clone, Copy)]
pub enum Compose {
    All,
    Any,
    When,
}

/// Observed values of one state (after a transition, or a hand-built ctx).
///
/// The root is an [`Object`]: on an observation (`Others::Unseen`), a missing
/// key is `Slot::Unseen`; on a whole value (`Others::Absent`), a missing key is
/// `Slot::Absent`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ValueCtx {
    pub root: Object,
    /// field name → observed wire geometry
    pub wire: BTreeMap<String, WireMeta>,
}

impl ValueCtx {
    /// A whole photo: every missing key is `Slot::Absent`.
    pub fn closed() -> Self {
        Self {
            root: Object::closed(),
            wire: BTreeMap::new(),
        }
    }

    /// What is known of `field`.
    pub fn read(&self, field: &str) -> &Slot {
        self.root.read(field)
    }

    pub fn is_whole(&self) -> bool {
        self.root.others == Others::Absent
    }

    /// One fact about `field`, as a photo slot.
    pub fn seen(mut self, field: &str, slot: Slot) -> Self {
        if slot.is_unseen_empty() && self.root.others == Others::Unseen {
            self.root.fields.remove(field);
        } else {
            self.root.fields.insert(field.into(), slot);
        }
        self
    }

    pub fn lit(self, field: &str, value: impl Into<String>) -> Self {
        self.seen(field, Slot::known(value))
    }

    pub fn num(self, field: &str, n: f64) -> Self {
        self.seen(field, Slot::num(n))
    }

    pub fn absent(self, field: &str) -> Self {
        self.seen(field, Slot::Absent)
    }

    pub fn unknown(self, field: &str) -> Self {
        self.seen(field, Slot::unknown())
    }

    /// Nothing is known of `field` any more: not its value, and not whether it
    /// is there. `Present(Partial::Unseen)` would say it is there.
    pub fn forget(mut self, field: &str) -> Self {
        if self.root.others == Others::Absent {
            self.root.fields.insert(field.into(), Slot::unseen());
        } else {
            self.root.fields.remove(field);
        }
        self
    }

    pub fn array(self, field: &str) -> Self {
        self.array_of(field, Vec::new())
    }

    pub fn array_of(self, field: &str, xs: Vec<Slot>) -> Self {
        self.seen(field, Slot::list(xs))
    }

    pub fn record(
        self,
        field: &str,
        fields: impl IntoIterator<Item = (String, Slot)>,
    ) -> Self {
        self.seen(field, Slot::object(fields.into_iter().collect()))
    }

    pub fn with_wire(mut self, field: &str, pos: usize, len: usize) -> Self {
        self.wire.insert(
            field.into(),
            WireMeta {
                pos: Some(pos),
                len: Some(len),
            },
        );
        self
    }

    /// Rule out `lit` on `field` (`else` of `field == lit`). Lives inside the
    /// slot's `Unseen` set — overwritten automatically by any later write.
    pub fn exclude(mut self, field: &str, lit: impl Into<String>) -> Self {
        let lit = lit.into();
        match self.root.fields.get_mut(field) {
            Some(Slot::Unseen(ex)) => {
                ex.insert(lit);
            }
            Some(Slot::Present(Partial::Unseen(ex))) => {
                ex.insert(lit);
            }
            Some(_) => {}
            None => match self.root.others {
                Others::Unseen => {
                    let mut ex = BTreeSet::new();
                    ex.insert(lit);
                    self.root.fields.insert(field.into(), Slot::Unseen(ex));
                }
                Others::Absent => {}
            },
        }
        self
    }

    pub fn excluded(&self, field: &str) -> Option<&BTreeSet<String>> {
        self.read(field).except()
    }
}
