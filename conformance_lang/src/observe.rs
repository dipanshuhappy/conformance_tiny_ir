//! Observe = fold of `M`, `M = ValueCtx → ValueCtx` (last write wins).

use crate::absval::AbsVal;
use crate::ir::{Field, Schema, ValueCtx};

/// A relative, sequential wire observation.
///
/// Fragments compose without knowing where their caller will place them.  The
/// right fragment is shifted by the left fragment's extent; observing the
/// finished fragment seats those relative positions on the wire.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WireFragment {
    extent: usize,
    fields: Vec<(String, usize, usize)>,
}

impl WireFragment {
    /// The identity fragment.
    pub fn empty() -> Self {
        Self::default()
    }

    /// One emitted field occupying `len` wire units.
    pub fn emit(field: impl Into<String>, len: usize) -> Self {
        Self {
            extent: len,
            fields: vec![(field.into(), 0, len)],
        }
    }

    /// Sequential composition. The right fragment begins after the left one.
    pub fn concat(mut self, right: Self) -> Self {
        let shift = self.extent;
        self.fields.extend(
            right
                .fields
                .into_iter()
                .map(|(field, pos, len)| (field, pos + shift, len)),
        );
        self.extent += right.extent;
        self
    }

    pub fn extent(&self) -> usize {
        self.extent
    }

    /// Lower the relative fragment to Tiny's existing absolute wire facts.
    pub fn observe(self, origin: usize) -> ValueCtx {
        self.fields
            .into_iter()
            .fold(ValueCtx::default(), |ctx, (field, pos, len)| {
                ctx.with_wire(&field, origin + pos, len)
            })
    }
}

/// `None` is no label at all: nothing is known, not even that it is there.
fn fact_abs(fact: Fact) -> Option<AbsVal> {
    Some(match fact {
        Fact::Lit(s) => AbsVal::known(s),
        Fact::Num(n) => AbsVal::num(n),
        Fact::Absent => AbsVal::Absent,
        Fact::Unknown => AbsVal::Unknown,
        Fact::Unobserved => return None,
        Fact::OneOf(vs) => AbsVal::OneOf(vs.into_iter().collect()),
        // An item of a list is there, whatever it is.
        Fact::Array(xs) => AbsVal::Array(
            xs.into_iter()
                .map(|x| fact_abs(x).unwrap_or(AbsVal::Unknown))
                .collect(),
        ),
        // A member nothing is known of is a name that is not in the record.
        Fact::Record(m) => AbsVal::Record(
            m.into_iter()
                .filter_map(|(k, v)| Some((k, fact_abs(v)?)))
                .collect(),
        ),
        Fact::Wire { .. } => AbsVal::Unknown,
    })
}

/// One write into a `ValueCtx`. Unfold, layout, and fingers all emit these.
#[derive(Debug, Clone, PartialEq)]
pub enum Fact {
    Lit(String),
    /// A number, as a number. A camera that decodes an integer that enters an
    /// order must say so: the digits as text would order wrongly.
    Num(f64),
    Absent,
    /// Some value that **is there**; which one is not known.
    Unknown,
    /// Nothing is known — not the value, and not whether it is there. A write
    /// the observer could not read leaves the field like this.
    Unobserved,
    OneOf(Vec<String>),
    Array(Vec<Fact>),
    Record(std::collections::BTreeMap<String, Fact>),
    Wire { pos: usize, len: usize },
}

impl ValueCtx {
    /// Apply one fact. This *is* `M`.
    pub fn put(self, field: &str, fact: Fact) -> Self {
        match fact {
            Fact::Lit(s) => self.lit(field, s),
            Fact::Num(n) => self.seen(field, AbsVal::num(n)),
            Fact::Absent => self.absent(field),
            Fact::Unknown => self.unknown(field),
            Fact::Unobserved => self.forget(field),
            Fact::OneOf(vs) => self.one_of(field, vs),
            fact @ (Fact::Array(_) | Fact::Record(_)) => match fact_abs(fact) {
                Some(val) => self.seen(field, val),
                None => self.forget(field),
            },
            Fact::Wire { pos, len } => self.with_wire(field, pos, len),
        }
    }
}

/// Fold one `Fact` per Schema field. `read` uses `field.locator` (or the
/// Rust name) however the source is seated — layout JSON, live value, test.
pub fn observe(schema: &Schema, mut read: impl FnMut(&Field) -> Fact) -> ValueCtx {
    schema
        .fields
        .iter()
        .fold(ValueCtx::default(), |ctx, f| ctx.put(&f.name, read(f)))
}
