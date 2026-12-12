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

use crate::absval::Atom;
use crate::ir::{
    CmpOp, Field, Form, Invariant, Kind, Locator, Predicate, Range, Refine, Rewrite, Rule, Schema,
    WireMeta,
};
use crate::stdlib::{is, length, matches, multiple_of, one_of_atoms, range};

/// Domain names a frontend may cite (`eci`, `uuid`, a consumer's predicate).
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

/// Named rule bodies, as written. A JSON object on the wire — but held as a
/// list, so a duplicate alias is *seen*, not swallowed: one alias, one body.
/// The same body twice is the same rule; two bodies under one alias is the
/// dropped-invariant hazard, and it is loud ([`BuildError::RuleClash`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Defs(pub Vec<(String, Vec<InvData>)>);

impl<S: Into<String>> FromIterator<(S, Vec<InvData>)> for Defs {
    fn from_iter<I: IntoIterator<Item = (S, Vec<InvData>)>>(iter: I) -> Self {
        Defs(iter.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for Defs {
    /// Canonical: aliases in sorted order, whatever order they were written —
    /// so `content_id` does not read authoring order where order is not law.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut sorted: Vec<&(String, Vec<InvData>)> = self.0.iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let mut map = serializer.serialize_map(Some(sorted.len()))?;
        for (alias, body) in sorted {
            map.serialize_entry(alias, body)?;
        }
        map.end()
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Defs {
    /// Keeps every entry, duplicates included — the build decides whether a
    /// duplicate is the same rule or a clash. Swallowing one silently here
    /// would be a dropped invariant.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = Defs;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a map of rule name to rules")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut access: A,
            ) -> Result<Defs, A::Error> {
                let mut out = Vec::new();
                while let Some(entry) = access.next_entry()? {
                    out.push(entry);
                }
                Ok(Defs(out))
            }
        }
        deserializer.deserialize_map(V)
    }
}

/// A `Schema` written as data.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct SchemaData {
    pub name: String,
    #[cfg_attr(feature = "serde", serde(default))]
    pub width: Option<usize>,
    pub fields: Vec<FieldData>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub rewrites: Vec<RewriteData>,
    /// The rule for every name `fields` does not list. Left out: no rule.
    #[cfg_attr(feature = "serde", serde(default))]
    pub rest: Option<Vec<InvData>>,
    /// Rules with a name, for `use` — in this schema and in the ones nested
    /// in it. A rule may use itself: that is what the name is for.
    #[cfg_attr(feature = "serde", serde(default))]
    pub defs: Defs,
}

#[cfg(feature = "serde")]
impl SchemaData {
    /// The schema's true name: `sha256:<hex>` of its canonical serialization.
    /// Same content, same id — across parses, authors, and alias order — so a
    /// report can cite exactly the law it ran under.
    pub fn content_id(&self) -> String {
        use sha2::Digest;
        let bytes = serde_json::to_vec(self).expect("SchemaData is data; it serializes");
        let digest = sha2::Sha256::digest(&bytes);
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        format!("sha256:{hex}")
    }
}

/// A `Field` written as data. `Locator` and `WireMeta` already are data.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct FieldData {
    pub name: String,
    pub locator: Locator,
    pub invariants: Vec<InvData>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub wire: Option<WireMeta>,
}

/// A `Rewrite` written as data. `Predicate` already is data.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct RewriteData {
    pub field: String,
    pub pred: Predicate,
    pub then: InvData,
}

/// `Invariant` as data. `Refine(RefineFn)` is the only arm that does not cross.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
#[derive(Debug, Clone, PartialEq)]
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
    /// Exactly one scalar of this kind. A data word: built here, like `Matches`.
    Is(Kind),
    /// Exactly one scalar, equal to one of these — of any kind.
    In(Vec<Atom>),
    /// One number inside these bounds.
    Range(Range),
    /// One number that is a whole number of this (whole) step.
    MultipleOf(f64),
    /// The length of a string, in code points, or of a list, in items.
    Length {
        #[cfg_attr(feature = "serde", serde(default))]
        min: Option<usize>,
        #[cfg_attr(feature = "serde", serde(default))]
        max: Option<usize>,
    },
    Nested(SchemaData),
    /// A list, and this rule on every item of it.
    Each(Box<InvData>),
    /// A list, and this rule on every item from one place on.
    EachFrom(usize, Box<InvData>),
    /// Exactly one of these.
    One(Vec<InvData>),
    /// A rule from `defs`, by name.
    Use(String),
    /// A list, and this rule on the item at one place.
    Item(usize, Box<InvData>),
    /// This slot equals the photo's value at a dotted path.
    EqField(String),
    /// This slot ≤ / < / ≥ / > the photo's number at a dotted path.
    LeField(String),
    LtField(String),
    GeField(String),
    GtField(String),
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
    #[error("`{schema}.{field}`: no rule named `{name}`")]
    UnknownRule {
        schema: String,
        field: String,
        name: String,
    },
    #[error("`{schema}.{field}`: multipleOf({step}) is not a whole, non-zero step")]
    BadStep {
        schema: String,
        field: String,
        step: f64,
    },
    #[error("`{schema}`: rule `{name}` is defined twice with different bodies; one alias names one rule")]
    RuleClash { schema: String, name: String },
}

impl BuildError {
    fn bad_step(site: &Site<'_>, step: f64) -> Self {
        BuildError::BadStep {
            schema: site.schema.into(),
            field: site.field.into(),
            step,
        }
    }
}

/// Where a lowering error happened. Carried so the message names the slot.
struct Site<'a> {
    schema: &'a str,
    field: &'a str,
}

/// What a name in the data may stand for while it is lowered. `bodies` keeps
/// each alias's body as written, so a re-declaration can be told apart: the
/// same body is the same rule, a different one is a clash.
#[derive(Clone)]
struct Names<'a> {
    refines: &'a Refines,
    rules: BTreeMap<String, Rule>,
    bodies: BTreeMap<String, Vec<InvData>>,
}

impl SchemaData {
    /// Lower data to the one `Schema`. Domain names resolve through `refines`.
    pub fn build(self, refines: &Refines) -> Result<Schema, BuildError> {
        self.build_in(&Names {
            refines,
            rules: BTreeMap::new(),
            bodies: BTreeMap::new(),
        })
    }

    fn build_in(self, outer: &Names<'_>) -> Result<Schema, BuildError> {
        let name = self.name;
        // Every name exists before any body is lowered, so a body can use its
        // own name, or one defined after it. One alias names one rule: a
        // re-declaration with the same body *is* that rule (reused, not
        // rebound); a different body is a loud clash, inside one `defs` or
        // across nesting alike.
        let mut names = outer.clone();
        let mut fresh = Vec::new();
        for (alias, body) in self.defs.0 {
            match names.bodies.get(&alias) {
                Some(known) if *known == body => {}
                Some(_) => {
                    return Err(BuildError::RuleClash {
                        schema: name,
                        name: alias,
                    })
                }
                None => {
                    names.bodies.insert(alias.clone(), body.clone());
                    names.rules.insert(alias.clone(), Rule::named(alias.clone()));
                    fresh.push((alias, body));
                }
            }
        }
        let refines = &names;
        for (rule, body) in fresh {
            let site = Site {
                schema: &name,
                field: &rule,
            };
            let body = lower_each(body, refines, &site)?;
            names.rules[&rule].bind(match body.len() {
                1 => body.into_iter().next().expect("one"),
                _ => Invariant::All(body),
            });
        }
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
        let rest = match self.rest {
            None => None,
            Some(rules) => {
                let site = Site {
                    schema: &name,
                    field: "(rest)",
                };
                Some(lower_each(rules, refines, &site)?)
            }
        };
        Ok(Schema {
            name,
            width: self.width,
            fields,
            rewrites,
            rest,
        })
    }
}

fn lower(inv: InvData, refines: &Names<'_>, site: &Site<'_>) -> Result<Invariant, BuildError> {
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
                .refines
                .get(&name)
                .cloned()
                .ok_or_else(|| BuildError::UnknownRefine {
                    schema: site.schema.into(),
                    field: site.field.into(),
                    name,
                })?
        }
        InvData::Is(kind) => is(kind),
        InvData::In(values) => one_of_atoms(values),
        InvData::Range(bounds) => range(bounds),
        InvData::MultipleOf(step) => {
            multiple_of(step).map_err(|_| BuildError::bad_step(site, step))?
        }
        InvData::Length { min, max } => length(min, max),
        InvData::Nested(inner) => Invariant::Nested(Box::new(inner.build_in(refines)?)),
        InvData::Each(rule) => Invariant::Each {
            from: 0,
            rule: Box::new(lower(*rule, refines, site)?),
        },
        InvData::EachFrom(from, rule) => Invariant::Each {
            from,
            rule: Box::new(lower(*rule, refines, site)?),
        },
        InvData::One(xs) => Invariant::One(lower_each(xs, refines, site)?),
        InvData::Use(name) => match refines.rules.get(&name) {
            Some(rule) => rule.used(),
            None => {
                return Err(BuildError::UnknownRule {
                    schema: site.schema.into(),
                    field: site.field.into(),
                    name,
                })
            }
        },
        InvData::Item(at, rule) => Invariant::Item(at, Box::new(lower(*rule, refines, site)?)),
        InvData::EqField(other) => Invariant::CmpField(CmpOp::Eq, other),
        InvData::LeField(other) => Invariant::CmpField(CmpOp::Le, other),
        InvData::LtField(other) => Invariant::CmpField(CmpOp::Lt, other),
        InvData::GeField(other) => Invariant::CmpField(CmpOp::Ge, other),
        InvData::GtField(other) => Invariant::CmpField(CmpOp::Gt, other),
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
    refines: &Names<'_>,
    site: &Site<'_>,
) -> Result<Vec<Invariant>, BuildError> {
    xs.into_iter().map(|x| lower(x, refines, site)).collect()
}
