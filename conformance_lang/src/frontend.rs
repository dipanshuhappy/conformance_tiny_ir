//! Frontend — **data → Schema**. A frontend is not a checker.
//!
//! Only one thing in the IR cannot be written down as data: a refine is a live
//! `a → Score`, so it crosses no language boundary. Everything else already is
//! data. `InvData` is therefore `Invariant` with that one arm replaced by two
//! that *are* data:
//!
//! * `Matches(pattern)` — the frontend builds the refine itself; no host needed.
//! * `Refine(name)` — the consumer resolves the name through [`Refines`].
//!
//! The name never enters the `Schema`. Resolution happens here, at build time,
//! and an unresolved name is a **Schema-construction error** — never a dropped
//! invariant and never a `Fail`. Dropping it would leave a Schema that is green
//! and cannot go red.

use std::collections::BTreeMap;

use crate::ir::{Field, Form, Invariant, Locator, Predicate, Refine, Rewrite, Schema, WireMeta};
use crate::stdlib::matches;

/// Domain names a frontend may cite (`eci`, `uuid`, a recon predicate).
///
/// Erased to `Invariant` at insert — the same erase the Schema boundary does.
#[derive(Debug, Clone, Default)]
pub struct Refines {
    map: BTreeMap<String, Invariant>,
}

impl Refines {
    pub fn new() -> Self {
        Self::default()
    }

    /// Name one `Refine a`. `fn eci() -> Refine<str>` is the usual source.
    pub fn with<A: ?Sized>(mut self, name: impl Into<String>, refine: Refine<A>) -> Self {
        self.map.insert(name.into(), refine.into());
        self
    }

    pub fn get(&self, name: &str) -> Option<&Invariant> {
        self.map.get(name)
    }
}

/// A `Schema` written as data.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone)]
pub struct SchemaData {
    pub name: String,
    #[cfg_attr(feature = "serde", serde(default))]
    pub width: Option<usize>,
    pub fields: Vec<FieldData>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub rewrites: Vec<RewriteData>,
}

/// A `Field` written as data. `Locator` and `WireMeta` already are data.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone)]
pub struct FieldData {
    pub name: String,
    pub locator: Locator,
    pub invariants: Vec<InvData>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub wire: Option<WireMeta>,
}

/// A `Rewrite` written as data. `Predicate` already is data.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone)]
pub struct RewriteData {
    pub field: String,
    pub pred: Predicate,
    pub then: InvData,
}

/// `Invariant` as data. `Refine(RefineFn)` is the only arm that does not cross.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
#[derive(Debug, Clone)]
pub enum InvData {
    OneOf(Vec<String>),
    Defined,
    Absent,
    Shape(Form),
    Unique,
    /// Full-string pattern. Built here — a pattern *is* data.
    Matches(String),
    /// A domain name. Resolved through [`Refines`]; never reaches the Schema.
    Refine(String),
    Nested(SchemaData),
    At(usize),
    Width(usize),
    When {
        pred: Predicate,
        then: Box<InvData>,
    },
    All(Vec<InvData>),
    Any(Vec<InvData>),
}

/// Building a Schema failed. This is not a `Fail` — no photo was scored.
#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    #[error("`{schema}.{field}`: no refine named `{name}`")]
    UnknownRefine {
        schema: String,
        field: String,
        name: String,
    },
    #[error("`{schema}.{field}`: matches({pattern:?}) is not a pattern: {source}")]
    BadPattern {
        schema: String,
        field: String,
        pattern: String,
        #[source]
        source: regex::Error,
    },
}

/// Where a lowering error happened. Carried so the message names the slot.
struct Site<'a> {
    schema: &'a str,
    field: &'a str,
}

impl SchemaData {
    /// Lower data to the one `Schema`. Domain names resolve through `refines`.
    pub fn build(self, refines: &Refines) -> Result<Schema, BuildError> {
        let name = self.name;
        let mut fields = Vec::with_capacity(self.fields.len());
        for f in self.fields {
            let site = Site {
                schema: &name,
                field: &f.name,
            };
            let mut invariants = Vec::with_capacity(f.invariants.len());
            for inv in f.invariants {
                invariants.push(lower(inv, refines, &site)?);
            }
            fields.push(Field {
                name: f.name.clone(),
                locator: f.locator,
                invariants,
                wire: f.wire,
            });
        }
        let mut rewrites = Vec::with_capacity(self.rewrites.len());
        for r in self.rewrites {
            let site = Site {
                schema: &name,
                field: &r.field,
            };
            let then = lower(r.then, refines, &site)?;
            rewrites.push(Rewrite {
                field: r.field,
                pred: r.pred,
                then,
            });
        }
        Ok(Schema {
            name,
            width: self.width,
            fields,
            rewrites,
        })
    }
}

fn lower(inv: InvData, refines: &Refines, site: &Site<'_>) -> Result<Invariant, BuildError> {
    Ok(match inv {
        InvData::OneOf(vs) => Invariant::OneOf(vs),
        InvData::Defined => Invariant::Defined,
        InvData::Absent => Invariant::Absent,
        InvData::Shape(form) => Invariant::Shape(form),
        InvData::Unique => Invariant::Unique,
        InvData::At(n) => Invariant::At(n),
        InvData::Width(n) => Invariant::Width(n),
        InvData::Matches(pattern) => matches(&pattern)
            .map_err(|source| BuildError::BadPattern {
                schema: site.schema.into(),
                field: site.field.into(),
                pattern,
                source,
            })?
            .into(),
        InvData::Refine(name) => {
            refines
                .get(&name)
                .cloned()
                .ok_or_else(|| BuildError::UnknownRefine {
                    schema: site.schema.into(),
                    field: site.field.into(),
                    name,
                })?
        }
        InvData::Nested(inner) => Invariant::Nested(Box::new(inner.build(refines)?)),
        InvData::When { pred, then } => Invariant::When {
            pred,
            then: Box::new(lower(*then, refines, site)?),
        },
        InvData::All(xs) => Invariant::All(lower_each(xs, refines, site)?),
        InvData::Any(xs) => Invariant::Any(lower_each(xs, refines, site)?),
    })
}

fn lower_each(
    xs: Vec<InvData>,
    refines: &Refines,
    site: &Site<'_>,
) -> Result<Vec<Invariant>, BuildError> {
    xs.into_iter().map(|x| lower(x, refines, site)).collect()
}
