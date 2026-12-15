//! `Core` — the 7-primitive program IR (KAT + Structured Jumps + Calls) and
//! its Definitional Interpreter (`trait Sem` + [`interp`]).
//!
//! ```text
//! Core::Write(Target, Rhs)         atomic write (literal, copy, forget, reset)
//! Core::Assume(Cond)               filter/narrow the photo; dies (`Empty`) if impossible
//! Core::Seq(Vec<Core>)             sequence (`Seq([])` is skip)
//! Core::Branch(Mode, Vec<Core>)    `Must` (Opponent) or `May` (Hidden) fork
//! Core::Loop { label, body }       repeat until `Break` or `Return`
//! Core::Jump(Jump)                 `Return`, `Break(label)`, `Continue(label)`
//! Core::Call(String)               call a named helper in the program table
//! ```
//!
//! Any frontend (Rust `syn`, future `rustc` MIR, future TypeScript/JS) can lower
//! into `Core`, and any backend (`OutcomeSem`, future concrete/SMT/Lean) can
//! interpret `Core` through [`Sem`].

use std::collections::{BTreeMap, BTreeSet};

use crate::absval::{Partial, Slot};
use crate::check::{eval_rewrites, eval_schema, CheckReport, Finding, FindingKind};
use crate::ir::{Schema, ValueCtx};
use crate::observe::Fact;
use crate::step::{star_outcome, Flow, Mode, Outcome, Trip, Verdict};

/// Where a [`Core::Write`] writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Field(String),
    /// Every field of the subject (used for `Reset` / `Forget`).
    All,
}

/// What a [`Core::Write`] writes.
#[derive(Debug, Clone, PartialEq)]
pub enum Rhs {
    Fact(Fact),
    CopyField(String),
    /// Wipe every field to `Slot::Unseen` (fresh struct literal or unknown whole-value overwrite).
    Reset,
    /// Forget the target field(s) (`Slot::Unseen`).
    Forget,
}

/// Condition guarding [`Core::Assume`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cond {
    FieldEq(String, String),
    FieldNe(String, String),
    FieldIn(String, Vec<String>),
    FieldNotIn(String, Vec<String>),
    And(Vec<Cond>),
}

/// Structured control-flow exit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Jump {
    Return,
    Break(Option<String>),
    Continue(Option<String>),
}

impl Jump {
    pub fn is_for(&self, loop_label: &Option<String>) -> bool {
        match self {
            Jump::Return => false,
            Jump::Break(None) | Jump::Continue(None) => true,
            Jump::Break(Some(t)) | Jump::Continue(Some(t)) => loop_label.as_deref() == Some(t),
        }
    }
}

/// The 7-primitive program IR.
#[derive(Debug, Clone, PartialEq)]
pub enum Core {
    Write(Target, Rhs),
    Assume(Cond),
    Seq(Vec<Core>),
    Branch(Mode, Vec<Core>),
    Loop {
        label: Option<String>,
        body: Box<Core>,
    },
    Jump(Jump),
    Call(String),
}

impl Core {
    pub fn skip() -> Self {
        Core::Seq(Vec::new())
    }

    pub fn write(field: impl Into<String>, fact: Fact) -> Self {
        Core::Write(Target::Field(field.into()), Rhs::Fact(fact))
    }

    pub fn forget(field: impl Into<String>) -> Self {
        Core::Write(Target::Field(field.into()), Rhs::Forget)
    }

    pub fn reset() -> Self {
        Core::Write(Target::All, Rhs::Reset)
    }

    /// Every field name this `Core` statement can write, or `None` if it may
    /// write every field (`Target::All` or an unresolved `Call`).
    pub fn modified_fields(&self, fns: &BTreeMap<String, Core>) -> Option<BTreeSet<String>> {
        let mut out = BTreeSet::new();
        let mut visiting = BTreeSet::new();
        if self.collect_modified(fns, &mut visiting, &mut out) {
            Some(out)
        } else {
            None
        }
    }

    fn collect_modified(
        &self,
        fns: &BTreeMap<String, Core>,
        visiting: &mut BTreeSet<String>,
        out: &mut BTreeSet<String>,
    ) -> bool {
        match self {
            Core::Write(Target::Field(f), _) => {
                out.insert(f.clone());
                true
            }
            Core::Write(Target::All, _) => false,
            Core::Assume(_) | Core::Jump(_) => true,
            Core::Seq(xs) | Core::Branch(_, xs) => {
                xs.iter().all(|x| x.collect_modified(fns, visiting, out))
            }
            Core::Loop { body, .. } => body.collect_modified(fns, visiting, out),
            Core::Call(name) => {
                if !visiting.insert(name.clone()) {
                    return true;
                }
                let ok = match fns.get(name) {
                    Some(body) => body.collect_modified(fns, visiting, out),
                    None => false,
                };
                visiting.remove(name);
                ok
            }
        }
    }
}

/// Pluggable semantics for [`interp`] (Definitional Interpreter).
pub trait Sem {
    type State: Clone;
    type Out;

    fn unit(&self, state: Self::State) -> Self::Out;
    fn write(&self, state: Self::State, target: &Target, rhs: &Rhs) -> Self::Out;
    fn assume(&self, state: Self::State, cond: &Cond) -> Self::Out;
    fn seq(&self, first: Self::Out, next: &impl Fn(Self::State) -> Self::Out) -> Self::Out;
    fn branch(&self, mode: Mode, arms: Vec<Self::Out>) -> Self::Out;
    fn loop_(
        &self,
        state: Self::State,
        label: &Option<String>,
        body: &Core,
        run_body: &impl Fn(Self::State) -> Self::Out,
    ) -> Self::Out;
    fn jump(&self, state: Self::State, jump: &Jump) -> Self::Out;
    fn call(&self, state: Self::State, name: &str) -> Self::Out;
}

/// Universal Definitional Interpreter for [`Core`].
pub fn interp<S: Sem>(sem: &S, core: &Core, state: S::State) -> S::Out {
    match core {
        Core::Write(target, rhs) => sem.write(state, target, rhs),
        Core::Assume(cond) => sem.assume(state, cond),
        Core::Seq(stmts) => {
            let mut acc = sem.unit(state);
            for stmt in stmts {
                acc = sem.seq(acc, &|s| interp(sem, stmt, s));
            }
            acc
        }
        Core::Branch(mode, arms) => {
            let outs = arms.iter().map(|a| interp(sem, a, state.clone())).collect();
            sem.branch(*mode, outs)
        }
        Core::Loop { label, body } => sem.loop_(state, label, body, &|s| interp(sem, body, s)),
        Core::Jump(j) => sem.jump(state, j),
        Core::Call(name) => sem.call(state, name),
    }
}

/// Per-path state for [`OutcomeSem`].
#[derive(Debug, Clone)]
pub struct CoreState {
    pub ctx: ValueCtx,
    pub label: String,
    pub jump: Option<Jump>,
    pub rewrites: CheckReport,
}

impl CoreState {
    pub fn start(ctx: ValueCtx, label: impl Into<String>) -> Self {
        Self {
            ctx,
            label: label.into(),
            jump: None,
            rewrites: CheckReport::default(),
        }
    }
}

impl Flow for CoreState {
    fn goes_on(&self) -> bool {
        self.jump.is_none()
    }
}

/// Standard [`Sem`] backend interpreting [`Core`] into `Outcome<CoreState>`.
pub struct OutcomeSem<'a> {
    pub schema: &'a Schema,
    pub fns: &'a BTreeMap<String, Core>,
    pub loop_cap: usize,
    pub call_depth: usize,
}

const MAX_CALL_DEPTH: usize = 8;

impl<'a> OutcomeSem<'a> {
    pub fn new(schema: &'a Schema, fns: &'a BTreeMap<String, Core>) -> Self {
        Self {
            schema,
            fns,
            loop_cap: 32,
            call_depth: 0,
        }
    }

    fn forget_all(&self, ctx: ValueCtx) -> ValueCtx {
        self.schema
            .fields
            .iter()
            .fold(ctx, |c, f| c.forget(&f.name))
    }
}

impl Sem for OutcomeSem<'_> {
    type State = CoreState;
    type Out = Outcome<CoreState>;

    fn unit(&self, state: CoreState) -> Outcome<CoreState> {
        Outcome::unit(state)
    }

    fn write(&self, mut state: CoreState, target: &Target, rhs: &Rhs) -> Outcome<CoreState> {
        match (target, rhs) {
            (Target::All, Rhs::Reset | Rhs::Forget) => {
                state.ctx = self.forget_all(state.ctx);
                Outcome::unit(state)
            }
            (Target::Field(field), Rhs::Forget | Rhs::Reset) => {
                state.ctx = state.ctx.forget(field);
                Outcome::unit(state)
            }
            (Target::Field(field), Rhs::Fact(fact)) => {
                let rw = eval_rewrites(self.schema, &state.ctx, field, fact, Some(&state.label));
                state.rewrites.merge(rw);
                state.ctx = state.ctx.put(field, fact.clone());
                Outcome::unit(state)
            }
            (Target::Field(field), Rhs::CopyField(src)) => {
                let slot = state.ctx.read(src).clone();
                state.ctx = state.ctx.seen(field, slot);
                Outcome::unit(state)
            }
            (Target::All, _) => {
                state.ctx = self.forget_all(state.ctx);
                Outcome::unit(state)
            }
        }
    }

    fn assume(&self, state: CoreState, cond: &Cond) -> Outcome<CoreState> {
        assume_cond(state, cond)
    }

    fn seq(
        &self,
        first: Outcome<CoreState>,
        next: &impl Fn(CoreState) -> Outcome<CoreState>,
    ) -> Outcome<CoreState> {
        first.then(next)
    }

    fn branch(&self, mode: Mode, arms: Vec<Outcome<CoreState>>) -> Outcome<CoreState> {
        Outcome::fork(mode, arms)
    }

    fn loop_(
        &self,
        state: CoreState,
        label: &Option<String>,
        body: &Core,
        run_body: &impl Fn(CoreState) -> Outcome<CoreState>,
    ) -> Outcome<CoreState> {
        let modified = body.modified_fields(self.fns);
        let key = |s: &CoreState| (s.ctx.clone(), s.rewrites.findings.clone());
        let trip = |top: CoreState| -> Outcome<Trip<CoreState>> {
            run_body(top).map(&mut |mut s| match s.jump.take() {
                Some(j) if !j.is_for(label) => {
                    s.jump = Some(j);
                    Trip::Out(s)
                }
                Some(Jump::Break(_)) => Trip::Out(s),
                Some(Jump::Continue(_)) | None => Trip::Again(s),
                Some(Jump::Return) => unreachable!("Return fails is_for"),
            })
        };
        let widen = |mut top: CoreState| -> CoreState {
            top.ctx = match &modified {
                Some(fields) => fields.iter().fold(top.ctx, |c, f| c.forget(f)),
                None => self.forget_all(top.ctx),
            };
            top
        };
        star_outcome(state, &key, &trip, self.loop_cap, &widen)
    }

    fn jump(&self, mut state: CoreState, jump: &Jump) -> Outcome<CoreState> {
        state.jump = Some(jump.clone());
        Outcome::unit(state)
    }

    fn call(&self, mut state: CoreState, name: &str) -> Outcome<CoreState> {
        if self.call_depth >= MAX_CALL_DEPTH {
            state.ctx = self.forget_all(state.ctx);
            return Outcome::unit(state);
        }
        let Some(body) = self.fns.get(name) else {
            state.ctx = self.forget_all(state.ctx);
            return Outcome::unit(state);
        };
        let inner = OutcomeSem {
            schema: self.schema,
            fns: self.fns,
            loop_cap: self.loop_cap,
            call_depth: self.call_depth + 1,
        };
        interp(&inner, body, state).map(&mut |mut s| {
            // A `Return` inside the callee returns to the caller, not out of the caller.
            if matches!(s.jump, Some(Jump::Return)) {
                s.jump = None;
            }
            s
        })
    }
}

fn assume_cond(state: CoreState, cond: &Cond) -> Outcome<CoreState> {
    match cond {
        Cond::FieldEq(field, lit) => assume_in(state, field, std::slice::from_ref(lit)),
        Cond::FieldIn(field, lits) => assume_in(state, field, lits),
        Cond::FieldNe(field, lit) => assume_not_in(state, field, std::slice::from_ref(lit)),
        Cond::FieldNotIn(field, lits) => assume_not_in(state, field, lits),
        Cond::And(parts) => {
            let mut cur = Outcome::unit(state);
            for part in parts {
                cur = cur.bind(&|s| assume_cond(s, part));
            }
            cur
        }
    }
}

fn assume_in(state: CoreState, field: &str, lits: &[String]) -> Outcome<CoreState> {
    match state.ctx.read(field).clone() {
        Slot::Present(Partial::Scalar(atom)) if lits.iter().any(|l| atom.is_str(l)) => {
            Outcome::unit(state)
        }
        Slot::Present(Partial::Scalar(_)) | Slot::Absent => Outcome::Empty,
        Slot::Unseen(ex) | Slot::Present(Partial::Unseen(ex)) => {
            let open: Vec<_> = lits
                .iter()
                .filter(|l| !ex.contains(*l))
                .map(|l| {
                    let mut next = state.clone();
                    next.ctx = next.ctx.lit(field, l.clone());
                    Outcome::unit(next)
                })
                .collect();
            Outcome::must(open)
        }
        Slot::Present(Partial::List(_) | Partial::Object(_)) => Outcome::Empty,
    }
}

fn assume_not_in(mut state: CoreState, field: &str, lits: &[String]) -> Outcome<CoreState> {
    match state.ctx.read(field).clone() {
        Slot::Present(Partial::Scalar(atom)) if lits.iter().any(|l| atom.is_str(l)) => {
            Outcome::Empty
        }
        Slot::Present(Partial::Scalar(_))
        | Slot::Absent
        | Slot::Present(Partial::List(_) | Partial::Object(_)) => Outcome::unit(state),
        Slot::Unseen(_) | Slot::Present(Partial::Unseen(_)) => {
            state.ctx = lits.iter().fold(state.ctx, |c, l| c.exclude(field, l));
            Outcome::unit(state)
        }
    }
}

/// Score an [`Outcome`] of `(ctx, label, rewrites)` into `(Verdict, CheckReport)`
/// using 3-valued Game / MTS minimax.
///
/// - `Must`: Fail if ANY arm fails; Pass only if ALL arms pass; else CannotTell.
/// - `May`: Pass if ALL arms pass; Fail if ALL arms fail; else CannotTell
///   (demoting a `Fail` from a mixed `May` arm to an `Undecidable` finding so
///   `cannot-tell = "warn"` can still report it without falsely failing the build).
pub fn eval_outcome_report<T>(
    schema: &Schema,
    out: &Outcome<T>,
    score_leaf: &impl Fn(&T) -> CheckReport,
) -> (Verdict, CheckReport) {
    match eval_outcome_inner(schema, out, score_leaf) {
        Some(res) => res,
        None => (Verdict::Pass, CheckReport::default()),
    }
}

fn classify(report: &CheckReport) -> Verdict {
    if !report.ok() {
        Verdict::Fail
    } else if report
        .findings
        .iter()
        .any(|f| f.kind == FindingKind::Undecidable)
    {
        Verdict::CannotTell
    } else {
        Verdict::Pass
    }
}

fn eval_outcome_inner<T>(
    schema: &Schema,
    out: &Outcome<T>,
    score_leaf: &impl Fn(&T) -> CheckReport,
) -> Option<(Verdict, CheckReport)> {
    match out {
        Outcome::Empty => None,
        Outcome::Leaf(leaf) => {
            let report = score_leaf(leaf);
            let v = classify(&report);
            Some((v, report))
        }
        Outcome::Must(xs) => {
            let kids: Vec<_> = xs
                .iter()
                .filter_map(|o| eval_outcome_inner(schema, o, score_leaf))
                .collect();
            if kids.is_empty() {
                return None;
            }
            let any_fail = kids.iter().any(|(v, _)| *v == Verdict::Fail);
            let all_pass = kids.iter().all(|(v, _)| *v == Verdict::Pass);
            let mut merged = CheckReport::default();
            for (_, r) in kids {
                merged.merge(r);
            }
            let verdict = if any_fail {
                Verdict::Fail
            } else if all_pass {
                Verdict::Pass
            } else {
                Verdict::CannotTell
            };
            Some((verdict, merged))
        }
        Outcome::May(xs) => {
            let kids: Vec<_> = xs
                .iter()
                .filter_map(|o| eval_outcome_inner(schema, o, score_leaf))
                .collect();
            if kids.is_empty() {
                return None;
            }
            let all_pass = kids.iter().all(|(v, _)| *v == Verdict::Pass);
            let all_fail = kids.iter().all(|(v, _)| *v == Verdict::Fail);
            if all_pass {
                return Some((Verdict::Pass, CheckReport::default()));
            }
            if all_fail {
                let mut merged = CheckReport::default();
                for (_, r) in kids {
                    merged.merge(r);
                }
                return Some((Verdict::Fail, merged));
            }
            // Mixed May: neither proven Pass nor proven Fail. Demote any
            // single-arm Fail into an Undecidable finding so it never causes
            // a false compile error while still surfacing under `cannot-tell = "warn"`.
            let mut merged = CheckReport::default();
            for (_, r) in kids {
                for mut f in r.findings {
                    if f.kind == FindingKind::Fail {
                        f.kind = FindingKind::Undecidable;
                        f.message = format!("on an unread branch: {}", f.message);
                    }
                    merged.findings.push(f);
                }
                merged.skipped.extend(r.skipped);
            }
            // Guarantee at least one Undecidable finding when verdict is CannotTell.
            if merged.findings.is_empty() {
                merged.findings.push(Finding {
                    kind: FindingKind::Undecidable,
                    schema: schema.name.clone(),
                    field: "*".into(),
                    message: "unread branch could not be decided".into(),
                    site: None,
                });
            }
            Some((Verdict::CannotTell, merged))
        }
    }
}

/// Score a [`Core`] program directly against `schema` starting from `start`.
pub fn eval_core(
    schema: &Schema,
    fns: &BTreeMap<String, Core>,
    program: &Core,
    start: ValueCtx,
    site: impl Into<String>,
) -> (Verdict, CheckReport) {
    let sem = OutcomeSem::new(schema, fns);
    let outcome = interp(&sem, program, CoreState::start(start, site));
    eval_outcome_report(schema, &outcome, &|s| {
        let mut r = s.rewrites.clone();
        r.merge(eval_schema(schema, &s.ctx, Some(&s.label)));
        r
    })
}
