//! Tiny conformance IR.
//!
//! Primitives: **Schema · Field · Invariant · Predicate · Compose · Eval**
//!
//! Observe fills a `ValueCtx`. Eval scores it. Unfold is one Observe backend.

mod absval;
mod check;
pub mod core;
mod frontend;
mod ghost;
mod ir;
mod observe;
#[cfg(feature = "serde")]
mod photo;
#[cfg(feature = "build")]
pub mod build;
mod stdlib;
pub mod step;
mod unfold;

pub use absval::{
    fail, pass, undecidable, ApplyErr, Atom, Object, Others, Partial, Photo, PhotoArg, Score,
    Slot, Value,
};
pub use check::{
    eval_rewrite, eval_rewrites, eval_schema, CheckReport, Finding, FindingKind, Skip,
};
pub use core::{eval_core, eval_outcome_report, Core, CoreState, OutcomeSem, Sem};
pub use frontend::{BuildError, FieldData, InvData, Refines, RewriteData, SchemaData};
pub use ir::{
    CmpOp, Compose, Field, Form, Invariant, Kind, Locator, Predicate, Range, Refine, RefineFn,
    Rewrite, Rule, Schema, ValueCtx, WireMeta,
};
pub use ghost::GhostNs;
pub use observe::{joined, observe, Fact, WireFragment};
pub use stdlib::{
    absent, all, at, defined, each, each_from, eq_field, ge_field, gt_field, is, item, le_field,
    length, lt_field, matches, multiple_of, nested, one_of,
    one_of_atoms, or_absent, pred_defined, pred_eq, pred_in, range, BadStep,
    pred_not, refine, refine_on, refine_score, refine_score_on, rewrite, shape, unique, when, width,
};
pub use step::{Mode, Outcome, Verdict};
pub use unfold::{
    eval_crate, eval_files, eval_tree, eval_unfold, eval_unfold_named, unfold, unfold_outcomes,
    Observation,
};

/// Convenience: Msg toy schema used in README / tests.
pub fn msg_toy_schema() -> Schema {
    Schema {
        name: "Msg".into(),
        width: None,
        fields: vec![
            Field {
                name: "kind".into(),
                locator: Locator::Path("kind".into()),
                invariants: vec![one_of(&["hi", "bye"])],
                wire: None,
            },
            Field {
                name: "name".into(),
                locator: Locator::Path("name".into()),
                invariants: vec![when(pred_eq("kind", "hi"), defined())],
                wire: None,
            },
        ],
        rewrites: vec![],
        rest: None,
    }
}
