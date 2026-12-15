//! Unfold — one Observe backend. Walk `self` / `m` rewrite; path-split;
//! follow Known callee writes. Not the camera: layout and live Observe
//! never enter here.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path as FsPath, PathBuf};

use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::visit::Visit;
use syn::{
    parse_str, Attribute, BinOp, Block, Expr, ExprLit, FnArg, ImplItem, Item, ItemImpl, Lit,
    Member, Pat, Stmt, Token, Type,
};

use crate::absval::{Atom, Partial, Slot as PhotoSlot};
use crate::core::eval_outcome_report;
use crate::ir::{Schema, ValueCtx};
use crate::observe::Fact;
use crate::step::{star_outcome, Flow, Mode, Outcome, Trip};
use crate::{eval_rewrites, eval_schema, CheckReport, Finding, Skip};

const FOLLOW_DEPTH: usize = 8;

/// A loop is followed until no new photo appears at its top. That always ends
/// while fields hold literals from the source; this is the cut-off for a loop
/// that keeps making new ones. Past it the walk forgets instead of guessing.
const LOOP_PHOTOS: usize = 32;

/// One path's snapshot of the schema value.
#[derive(Debug, Clone)]
pub struct Observation {
    pub label: String,
    pub ctx: ValueCtx,
    pub rewrites: CheckReport,
}

#[derive(Clone)]
struct FnDef {
    name: String,
    subject: String,
    params: Vec<String>,
    is_tuple: bool,
    block: Block,
    except: Option<String>,
    /// The type of the `impl` it is in; `None` for a free fn or a trait.
    impl_ty: Option<String>,
    /// How it takes the subject: the receiver, or a parameter of the Schema's type.
    takes: Option<Takes>,
    /// What its author says it does: `#[reads("why")]` / `#[writes(f, "why")]`.
    said: Option<Said>,
    /// A body the walk may follow. A trait method with no default has none.
    has_body: bool,
    /// It returns a value of the Schema's type.
    returns_schema: bool,
}

/// How a fn takes the subject: the signature's word on whether it can write.
#[derive(Clone, Copy, PartialEq)]
enum Takes {
    /// `&self` / `&Msg`: cannot write it.
    Shared,
    /// `&mut self` / `&mut Msg`: can write any of it.
    Mut,
    /// `self` / `Msg`: takes it, and whatever comes back is a new value.
    Owned,
}

/// What an author says a fn does to the subject, with the reason.
#[derive(Clone)]
enum Said {
    Reads,
    Writes(BTreeSet<String>),
}

struct Path {
    label: String,
    ctx: ValueCtx,
    /// The fn has returned: this photo is an ending.
    done: bool,
    /// Not going on to the next line, and not returning: on its way to the
    /// end of a loop.
    jump: Option<Jump>,
    rewrites: CheckReport,
}

/// `break` or `continue`, and the loop it names (`None` is the nearest one).
enum Jump {
    Break(Option<String>),
    Continue(Option<String>),
}

impl Jump {
    /// This jump is for the loop called `name`.
    fn is_for(&self, name: &Option<String>) -> bool {
        let (Jump::Break(to) | Jump::Continue(to)) = self;
        to.is_none() || to == name
    }
}

/// When a loop body runs.
enum Trips<'e> {
    /// `while cond`: each trip is one more `if cond`.
    While(&'e Expr),
    /// `for`: no trip, or more. The walk cannot read which.
    Maybe,
    /// `loop`, `while true`: the body always runs. Only `break` or `return` leaves.
    Always,
    /// A `for` over a literal range that is never empty: the body runs at
    /// least once, and only after that may a trip leave.
    AtLeastOnce,
}

/// A literal `true` / `false`, through parens. A test that is a literal runs
/// as the literal says: `if true` has no else path.
fn literal_bool(expr: &Expr) -> Option<bool> {
    match peel(expr) {
        Expr::Lit(ExprLit {
            lit: Lit::Bool(b), ..
        }) => Some(b.value),
        _ => None,
    }
}

/// Whether a `for` over this literal range enters its body: `0..3` always
/// does, `3..3` never. A range the walk cannot read is `None` — both paths.
fn literal_range_enters(expr: &Expr) -> Option<bool> {
    let Expr::Range(range) = peel(expr) else {
        return None;
    };
    let int = |side: &Option<Box<Expr>>| -> Option<i128> {
        match peel(side.as_deref()?) {
            Expr::Lit(ExprLit {
                lit: Lit::Int(n), ..
            }) => n.base10_parse().ok(),
            _ => None,
        }
    };
    let (a, b) = (int(&range.start)?, int(&range.end)?);
    Some(match range.limits {
        syn::RangeLimits::HalfOpen(_) => a < b,
        syn::RangeLimits::Closed(_) => a <= b,
    })
}

/// A path goes on to the next line until it returns or jumps.
impl Flow for Path {
    fn goes_on(&self) -> bool {
        !self.done && self.jump.is_none()
    }
}

/// When two photos at the top of a loop are the same: the same values, and the
/// same findings on the way there, in any order.
struct TopKey(ValueCtx, Vec<Finding>);

impl PartialEq for TopKey {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0 && same_findings(&self.1, &other.1)
    }
}

impl Path {
    fn at(ctx: ValueCtx, label: String, done: bool) -> Self {
        Path {
            ctx,
            label,
            done,
            jump: None,
            rewrites: CheckReport::default(),
        }
    }
}

/// What an expression the walk does not follow could write of the subject.
///
/// It is a reading of the syntax, so it leans one way: anything that could be
/// a write counts as one. A place is written when it is assigned, borrowed
/// `&mut`, or has a method called on it that is not known to only read.
struct Scan<'a> {
    subject: &'a str,
    /// Every fn of the crate, and the Schema's type, for what a call can do.
    calls: Option<(&'a BTreeMap<String, Vec<FnDef>>, &'a str)>,
    /// `&mut subject` went somewhere: any field may have been written.
    all: bool,
    fields: BTreeSet<String>,
}

impl<'a> Scan<'a> {
    fn of(subject: &'a str) -> Self {
        Scan {
            subject,
            calls: None,
            all: false,
            fields: BTreeSet::new(),
        }
    }

    /// What a call not followed may have done to the subject, by the rule:
    /// an author's word, else the signature, else anything.
    fn call(&mut self, defs: &[&FnDef], fallback: Option<Takes>) {
        let mut said_or_signed = false;
        for def in defs {
            match (&def.said, def.takes) {
                (Some(Said::Reads), _) => {}
                (Some(Said::Writes(fields)), _) => self.fields.extend(fields.iter().cloned()),
                (None, Some(Takes::Shared)) => {}
                (None, Some(Takes::Mut | Takes::Owned)) | (None, None) => self.all = true,
            }
            said_or_signed = true;
        }
        if !said_or_signed {
            match fallback {
                Some(Takes::Shared) => {}
                _ => self.all = true,
            }
        }
    }

    /// The fns the crate has under `name` that could be the one called.
    /// On the subject, a method of its own type or of a trait.
    fn defs(&self, name: &str, on_subject: bool) -> Vec<&'a FnDef> {
        let Some((fns, ty)) = self.calls else {
            return Vec::new();
        };
        fns.get(name)
            .into_iter()
            .flatten()
            .filter(|d| !on_subject || d.impl_ty.is_none() || d.impl_ty.as_deref() == Some(ty))
            .filter(|d| !on_subject || d.takes.is_some())
            .collect()
    }

    /// `place` is written through. Which part of the subject is that?
    fn written(&mut self, place: &Expr) {
        let mut at = place;
        let mut field = None;
        loop {
            at = match at {
                Expr::Paren(p) => &p.expr,
                Expr::Group(g) => &g.expr,
                Expr::Reference(r) => &r.expr,
                Expr::Unary(u) => &u.expr,
                Expr::Try(t) => &t.expr,
                Expr::Index(i) => &i.expr,
                Expr::MethodCall(m) => &m.receiver,
                Expr::Field(f) => {
                    field = Some(member_name(&f.member));
                    &f.base
                }
                Expr::Path(p) if p.path.is_ident(self.subject) => {
                    match field {
                        Some(field) => {
                            self.fields.insert(field);
                        }
                        None => self.all = true,
                    }
                    return;
                }
                _ => return,
            };
        }
    }
}

impl<'ast> Visit<'ast> for Scan<'_> {
    fn visit_expr_reference(&mut self, r: &'ast syn::ExprReference) {
        if r.mutability.is_some() {
            self.written(&r.expr);
        }
        syn::visit::visit_expr_reference(self, r);
    }

    fn visit_expr_assign(&mut self, a: &'ast syn::ExprAssign) {
        self.written(&a.left);
        syn::visit::visit_expr_assign(self, a);
    }

    fn visit_expr_binary(&mut self, b: &'ast syn::ExprBinary) {
        if matches!(
            b.op,
            BinOp::AddAssign(_)
                | BinOp::SubAssign(_)
                | BinOp::MulAssign(_)
                | BinOp::DivAssign(_)
                | BinOp::RemAssign(_)
                | BinOp::BitXorAssign(_)
                | BinOp::BitAndAssign(_)
                | BinOp::BitOrAssign(_)
                | BinOp::ShlAssign(_)
                | BinOp::ShrAssign(_)
        ) {
            self.written(&b.left);
        }
        syn::visit::visit_expr_binary(self, b);
    }

    fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
        if is_subject(&m.receiver, self.subject) {
            // A method on the subject: its name says nothing, its signature does.
            let defs = self.defs(&m.method.to_string(), true);
            let known_read = only_reads(m).then_some(Takes::Shared);
            self.call(&defs, known_read);
        } else if !only_reads(m) {
            self.written(&m.receiver);
        }
        syn::visit::visit_expr_method_call(self, m);
    }

    fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
        let callee = path_last(&c.func);
        // `Ok(m)`, `Some(m)`, `Box::new(m)`, `T::from(m)`: wrapping it is not
        // changing it. A capital is a constructor, by Rust's own convention.
        let wraps = callee.as_deref().is_some_and(|n| {
            n.starts_with(|c: char| c.is_ascii_uppercase()) || (c.args.len() == 1 && matches!(n, "new" | "from"))
        });
        for arg in &c.args {
            // The subject handed over whole, or by `&mut`: what may the callee do?
            let handed = match arg {
                Expr::Reference(r) if r.mutability.is_some() && is_subject(&r.expr, self.subject) => Some(Takes::Mut),
                Expr::Path(_) if is_subject(arg, self.subject) && !wraps => Some(Takes::Owned),
                _ => None,
            };
            match handed {
                // Unknown callee: `&mut m` or `m` handed over may come back changed.
                Some(_) => {
                    let defs = callee.as_deref().map(|n| self.defs(n, false)).unwrap_or_default();
                    self.call(&defs, None);
                }
                None => self.visit_expr(arg),
            }
        }
        self.visit_expr(&c.func);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        let parser = Punctuated::<Expr, Token![,]>::parse_terminated;
        match parser.parse2(mac.tokens.clone()) {
            Ok(args) => {
                // `write!(place, …)` writes through its first argument with no `&mut`.
                let name = mac.path.segments.last().map(|s| s.ident.to_string());
                if matches!(name.as_deref(), Some("write" | "writeln")) {
                    if let Some(place) = args.first() {
                        self.written(place);
                    }
                }
                for arg in &args {
                    self.visit_expr(arg);
                }
            }
            // Not a list of expressions: the walk cannot read it at all.
            Err(_) => {
                let text = mac.tokens.to_string();
                if text
                    .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .any(|word| word == self.subject)
                {
                    self.all = true;
                }
            }
        }
    }
}

/// Methods taken to only read what they are called on. Any other method
/// called on a field of the subject may write it.
fn only_reads(m: &syn::ExprMethodCall) -> bool {
    match m.method.to_string().as_str() {
        // `Option::take()` empties; `iter.take(n)` reads.
        "take" => !m.args.is_empty(),
        "clone" | "to_string" | "to_owned" | "into" | "to_vec" | "borrow" | "as_str" | "as_ref"
        | "as_deref" | "as_bytes" | "as_slice" | "len" | "is_empty" | "is_some" | "is_none"
        | "is_ok" | "is_err" | "is_some_and" | "is_none_or" | "contains" | "contains_key"
        | "starts_with" | "ends_with" | "eq" | "ne" | "cmp" | "partial_cmp" | "hash" | "fmt"
        | "iter" | "chars" | "bytes" | "lines" | "split" | "trim" | "trim_start" | "trim_end"
        | "get" | "first" | "last" | "keys" | "values" | "to_lowercase" | "to_uppercase"
        | "to_ascii_lowercase" | "to_ascii_uppercase" | "replace" | "parse" | "cloned"
        | "copied" | "map" | "map_or" | "and_then" | "filter" | "ok_or" | "ok_or_else"
        | "unwrap" | "unwrap_or" | "unwrap_or_default" | "unwrap_or_else" | "expect" | "any"
        | "all" | "find" | "position" | "count" | "rev" | "skip" | "enumerate" | "zip"
        | "collect" | "join" | "concat" => true,
        _ => false,
    }
}

/// The call an expression makes, through `?` and the wrappers `peel` knows.
fn called(expr: &Expr) -> &Expr {
    match peel(expr) {
        Expr::Try(t) => peel(&t.expr),
        expr => expr,
    }
}

/// Whether an expression hands the subject, whole and by value, to a call.
/// A borrow (`&m`) is not a move; neither is what a closure does later.
struct Moves<'a> {
    subject: &'a str,
    found: bool,
}

impl<'ast> Visit<'ast> for Moves<'_> {
    fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
        self.found |= c.args.iter().any(|arg| bare(arg, self.subject));
        syn::visit::visit_expr_call(self, c);
    }
    fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
        self.found |= m.args.iter().any(|arg| bare(arg, self.subject));
        syn::visit::visit_expr_method_call(self, m);
    }
    fn visit_expr_closure(&mut self, _: &'ast syn::ExprClosure) {}
}

/// The subject itself, not borrowed and not a part of it.
fn bare(expr: &Expr, subject: &str) -> bool {
    match expr {
        Expr::Paren(p) => bare(&p.expr, subject),
        Expr::Path(p) => p.path.is_ident(subject),
        _ => false,
    }
}

/// Add the findings that are not there yet. Going round a loop again finds the
/// same thing again; one path reports it once.
fn add_new(into: &mut CheckReport, more: CheckReport) {
    for finding in more.findings {
        if !into.findings.contains(&finding) {
            into.findings.push(finding);
        }
    }
    into.skipped.extend(more.skipped);
}

fn same_findings(a: &[Finding], b: &[Finding]) -> bool {
    a.len() == b.len() && a.iter().all(|f| b.contains(f))
}

fn loop_name(label: &Option<syn::Label>) -> Option<String> {
    label.as_ref().map(|l| l.name.ident.to_string())
}

fn jump_name(to: &Option<syn::Lifetime>) -> Option<String> {
    to.as_ref().map(|l| l.ident.to_string())
}

struct Engine<'a> {
    schema: &'a Schema,
    fns: &'a BTreeMap<String, Vec<FnDef>>,
    subject: &'a str,
    depth: usize,
    /// Inside a followed constructor: what each parameter was given.
    vals: BTreeMap<String, Fact>,
    /// Inside `impl` of the Schema's type, where `Self { … }` builds one.
    self_is_schema: bool,
}

/// Parse `source`, observe every fn that rewrites a value of `schema`'s type.
/// `#[except("…")]` sites are omitted here (still in the follow map).
pub fn unfold(schema: &Schema, source: &str) -> Result<Vec<Observation>, String> {
    let (outcomes, _) = unfold_outcomes_ex(schema, source)?;
    Ok(outcomes
        .into_iter()
        .flat_map(Outcome::into_leaves)
        .collect())
}

/// Like [`unfold`], preserving each site's `Must` / `May` [`Outcome`] tree.
pub fn unfold_outcomes(
    schema: &Schema,
    source: &str,
) -> Result<Vec<Outcome<Observation>>, String> {
    Ok(unfold_outcomes_ex(schema, source)?.0)
}

fn unfold_outcomes_ex(
    schema: &Schema,
    source: &str,
) -> Result<(Vec<Outcome<Observation>>, Vec<Skip>), String> {
    let file: syn::File = parse_str(source).map_err(|e| e.to_string())?;
    let fns = collect_fns(&file, schema);
    Ok(unfold_sites(schema, &fns, &fns))
}

/// Run every site in `sites`, following calls through `fns` — the table of
/// the whole crate, of which `sites` may be one file.
fn unfold_sites(
    schema: &Schema,
    sites: &BTreeMap<String, Vec<FnDef>>,
    fns: &BTreeMap<String, Vec<FnDef>>,
) -> (Vec<Outcome<Observation>>, Vec<Skip>) {
    let mut skipped = Vec::new();
    let mut out = Vec::new();
    for def in sites.values().flatten() {
        if !def.is_tuple {
            continue;
        }
        if let Some(reason) = &def.except {
            skipped.push(Skip {
                site: def.name.clone(),
                reason: reason.clone(),
            });
            continue;
        }
        let engine = Engine {
            schema,
            fns,
            subject: &def.subject,
            depth: 0,
            vals: BTreeMap::new(),
            self_is_schema: def.impl_ty.as_deref() == Some(schema.name.as_str()),
        };
        let site_out = engine.run(def);
        if !site_out.is_empty() {
            out.push(site_out);
        }
    }
    // Every place a value of the Schema's type is built, in any fn.
    for def in sites.values().flatten() {
        if def.has_body && def.except.is_none() {
            let mut builds = Builds {
                schema,
                fns,
                def,
                out: Vec::new(),
            };
            builds.block(&def.block, true);
            out.extend(builds.out);
        }
    }
    (out, skipped)
}

/// Where a value of the Schema's type is made, in one fn, and what it is.
///
/// A struct literal is photographed from what is written in it. `let m = …`
/// of one is followed with `m` as the subject to the end of its block. A
/// constructor is followed into, with its parameters bound to the arguments.
/// A literal that a site already scores — the ending of a fn that takes a
/// `Msg`, or what is assigned to a value being followed — is not scored twice.
struct Builds<'a> {
    schema: &'a Schema,
    fns: &'a BTreeMap<String, Vec<FnDef>>,
    def: &'a FnDef,
    out: Vec<Outcome<Observation>>,
}

impl<'a> Builds<'a> {
    fn engine<'s>(&'s self, subject: &'s str) -> Engine<'s> {
        Engine {
            schema: self.schema,
            fns: self.fns,
            subject,
            depth: 0,
            vals: BTreeMap::new(),
            self_is_schema: self.self_is_schema(),
        }
    }

    fn self_is_schema(&self) -> bool {
        self.def.impl_ty.as_deref() == Some(self.schema.name.as_str())
    }

    /// This expression makes a new value of the Schema's type.
    fn builds(&self, expr: &Expr, typed: bool) -> bool {
        let expr = called(expr);
        match expr {
            Expr::Struct(s) => self.is_schema_path(&s.path),
            Expr::Call(c) if is_default(expr) => {
                typed
                    || matches!(&*c.func, Expr::Path(p)
                        if p.qself.as_ref().is_some_and(|q| type_last_ident(&q.ty).as_deref() == Some(self.schema.name.as_str()))
                            || p.path.segments.iter().any(|s| self.names_schema(&s.ident.to_string())))
            }
            Expr::Call(c) => path_last(&c.func).is_some_and(|name| find_ctor(self.fns, &name).is_some()),
            _ => false,
        }
    }

    fn names_schema(&self, ident: &str) -> bool {
        ident == self.schema.name || (ident == "Self" && self.self_is_schema())
    }

    fn is_schema_path(&self, path: &syn::Path) -> bool {
        path.segments.last().is_some_and(|s| self.names_schema(&s.ident.to_string()))
    }

    /// A value made here, not bound: score it as it is made.
    fn standalone(&mut self, expr: &Expr) {
        let label = format!("{}.built", self.def.name);
        let found = self
            .engine("__value")
            .apply_value(expr, ValueCtx::default())
            .map(&mut |p| Observation {
                label: label.clone(),
                ctx: p.ctx,
                rewrites: p.rewrites,
            });
        if !found.is_empty() {
            self.out.push(found);
        }
    }

    /// `tail`: this block's value is what the fn returns.
    fn block(&mut self, block: &Block, tail: bool) {
        for (i, stmt) in block.stmts.iter().enumerate() {
            let last = i + 1 == block.stmts.len();
            match stmt {
                Stmt::Local(local) => {
                    if let (Some((name, typed)), Some(init)) = (bound_name(local, self.schema), &local.init) {
                        let followed_already = self.def.is_tuple && name == self.def.subject;
                        if self.builds(&init.expr, typed) && !followed_already {
                            let label = format!("{}.let {name}", self.def.name);
                            let found = self
                                .engine(&name)
                                .exec_seq(&block.stmts[i..], ValueCtx::default(), label, tail)
                                .map(&mut |p| Observation {
                                    label: p.label,
                                    ctx: p.ctx,
                                    rewrites: p.rewrites,
                                });
                            if !found.is_empty() {
                                self.out.push(found);
                            }
                            continue;
                        }
                    }
                    if let Some(init) = &local.init {
                        self.expr(&init.expr, false);
                        if let Some((_, diverge)) = &init.diverge {
                            self.expr(diverge, false);
                        }
                    }
                }
                Stmt::Expr(expr, semi) => self.expr(expr, tail && last && semi.is_none()),
                Stmt::Macro(m) => self.mac(&m.mac),
                Stmt::Item(_) => {}
            }
        }
    }

    fn expr(&mut self, expr: &Expr, tail: bool) {
        // In a fn that takes a value of the Schema's type, what it returns is
        // that site's ending photo: scored there.
        let scored_by_site = self.def.is_tuple && tail;
        match expr {
            Expr::Struct(s) if self.is_schema_path(&s.path) => {
                if !scored_by_site {
                    self.standalone(expr);
                }
                for field in &s.fields {
                    self.expr(&field.expr, false);
                }
            }
            Expr::Call(c) if self.builds(expr, false) => {
                if !scored_by_site {
                    self.standalone(expr);
                }
                for arg in &c.args {
                    self.expr(arg, false);
                }
            }
            Expr::Return(r) => {
                if let Some(value) = &r.expr {
                    self.expr(value, true);
                }
            }
            Expr::If(i) => {
                self.expr(&i.cond, false);
                self.block(&i.then_branch, tail);
                if let Some((_, other)) = &i.else_branch {
                    self.expr(other, tail);
                }
            }
            Expr::Match(m) => {
                self.expr(&m.expr, false);
                for arm in &m.arms {
                    if let Some((_, guard)) = &arm.guard {
                        self.expr(guard, false);
                    }
                    self.expr(&arm.body, tail);
                }
            }
            Expr::Block(b) => self.block(&b.block, tail),
            Expr::Paren(p) => self.expr(&p.expr, tail),
            // What is assigned to a value is scored by whichever walk follows it.
            Expr::Assign(a) => {
                if !self.builds(&a.right, false) {
                    self.expr(&a.right, false);
                }
            }
            Expr::Closure(c) => self.expr(&c.body, false),
            Expr::Macro(m) => self.mac(&m.mac),
            _ => {
                let mut kids = Kids(self);
                syn::visit::visit_expr(&mut kids, expr);
            }
        }
    }

    fn mac(&mut self, mac: &syn::Macro) {
        let parser = Punctuated::<Expr, Token![,]>::parse_terminated;
        if let Ok(args) = parser.parse2(mac.tokens.clone()) {
            for arg in &args {
                self.expr(arg, false);
            }
        }
    }
}

/// The expressions directly inside one: each is scanned in turn.
struct Kids<'b, 'a>(&'b mut Builds<'a>);

impl<'ast> Visit<'ast> for Kids<'_, '_> {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        self.0.expr(expr, false);
    }
    fn visit_block(&mut self, block: &'ast Block) {
        self.0.block(block, false);
    }
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.0.mac(mac);
    }
}

/// `let m = …` or `let m: Msg = …`: the name, and whether its type is written as the Schema's.
fn bound_name(local: &syn::Local, schema: &Schema) -> Option<(String, bool)> {
    match &local.pat {
        Pat::Ident(id) => Some((id.ident.to_string(), false)),
        Pat::Type(t) => {
            let Pat::Ident(id) = &*t.pat else { return None };
            let typed = type_last_ident(&t.ty).as_deref() == Some(schema.name.as_str());
            Some((id.ident.to_string(), typed))
        }
        _ => None,
    }
}

/// The one fn that makes a value of the Schema's type from its arguments: it
/// returns one and takes none. Two under a name are not followed.
fn find_ctor<'a>(fns: &'a BTreeMap<String, Vec<FnDef>>, name: &str) -> Option<&'a FnDef> {
    let mut made = fns
        .get(name)?
        .iter()
        .filter(|d| d.has_body && d.returns_schema && d.takes.is_none());
    let one = made.next()?;
    made.next().is_none().then_some(one)
}

fn score_observation(schema: &Schema, ob: &Observation) -> CheckReport {
    let mut r = ob.rewrites.clone();
    r.merge(eval_schema(schema, &ob.ctx, Some(&ob.label)));
    r
}

fn outcome_matches_name(out: &Outcome<Observation>, name: &str, prefix: &str) -> bool {
    match out {
        Outcome::Empty => false,
        Outcome::Leaf(ob) => ob.label == name || ob.label.starts_with(prefix),
        Outcome::Must(xs) | Outcome::May(xs) => {
            xs.iter().any(|o| outcome_matches_name(o, name, prefix))
        }
    }
}

pub fn eval_unfold(schema: &Schema, source: &str) -> Result<CheckReport, String> {
    let (outcomes, skipped) = unfold_outcomes_ex(schema, source)?;
    let mut report = CheckReport {
        skipped,
        ..CheckReport::default()
    };
    for out in &outcomes {
        let (_, r) = eval_outcome_report(schema, out, &|ob| score_observation(schema, ob));
        report.merge(r);
    }
    Ok(report)
}

/// Unfold `source`, eval only paths that belong to `name` (and its `then`/`else` crumbs).
/// Callees followed from that fn are included; other top-level fns are not.
pub fn eval_unfold_named(schema: &Schema, source: &str, name: &str) -> Result<CheckReport, String> {
    let (outcomes, skipped) = unfold_outcomes_ex(schema, source)?;
    if let Some(s) = skipped.iter().find(|s| s.site == name) {
        return Ok(CheckReport {
            skipped: vec![s.clone()],
            ..CheckReport::default()
        });
    }
    let mut report = CheckReport::default();
    let prefix = format!("{name}.");
    let mut any = false;
    for out in &outcomes {
        if outcome_matches_name(out, name, &prefix) {
            any = true;
            let (_, r) = eval_outcome_report(schema, out, &|ob| score_observation(schema, ob));
            report.merge(r);
        }
    }
    if !any {
        return Err(format!(
            "no unfold paths for `{name}` (need a param/receiver of type {})",
            schema.name
        ));
    }
    Ok(report)
}

/// Driver: Unfold every `.rs` under `{manifest_dir}/src` at expand time.
/// Schema is the default site opt-in. Same backend as `eval_unfold` — not a new camera.
pub fn eval_crate(
    schema: &Schema,
    manifest_dir: impl AsRef<FsPath>,
) -> Result<CheckReport, String> {
    eval_tree(schema, &manifest_dir.as_ref().join("src"))
}

pub fn eval_tree(schema: &Schema, dir: &FsPath) -> Result<CheckReport, String> {
    if !dir.exists() {
        return Ok(CheckReport::default());
    }
    eval_files(schema, &rust_files(dir)?)
}

/// Unfold these files as one crate: one table of fns, so a call is followed
/// into whichever of them holds it. A file that is not listed is not read.
pub fn eval_files(schema: &Schema, paths: &[PathBuf]) -> Result<CheckReport, String> {
    let mut report = CheckReport::default();
    let mut files = Vec::new();
    let mut fns: BTreeMap<String, Vec<FnDef>> = BTreeMap::new();
    for path in paths.iter().cloned() {
        let src = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let file: syn::File = parse_str(&src).map_err(|e| format!("{}: {e}", path.display()))?;
        let here = collect_fns(&file, schema);
        for (name, defs) in &here {
            fns.entry(name.clone()).or_default().extend(defs.iter().cloned());
        }
        files.push((path, here));
    }
    for (path, sites) in files {
        let (outcomes, skipped) = unfold_sites(schema, &sites, &fns);
        let mut one = CheckReport {
            skipped,
            ..CheckReport::default()
        };
        for out in &outcomes {
            let (_, r) = eval_outcome_report(schema, out, &|ob| score_observation(schema, ob));
            one.merge(r);
        }
        let file = path.display().to_string();
        for f in &mut one.findings {
            f.site = Some(match &f.site {
                Some(site) => format!("{file}::{site}"),
                None => file.clone(),
            });
        }
        for s in &mut one.skipped {
            s.site = format!("{file}::{}", s.site);
        }
        report.merge(one);
    }
    Ok(report)
}

fn rust_files(dir: &FsPath) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    rust_files_into(dir, &mut out)?;
    out.sort();
    Ok(out)
}

fn rust_files_into(dir: &FsPath, out: &mut Vec<PathBuf>) -> Result<(), String> {
    for ent in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let ent = ent.map_err(|e| e.to_string())?;
        let p = ent.path();
        if p.is_dir() {
            rust_files_into(&p, out)?;
        } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(p);
        }
    }
    Ok(())
}

fn collect_fns(file: &syn::File, schema: &Schema) -> BTreeMap<String, Vec<FnDef>> {
    let mut fns: BTreeMap<String, Vec<FnDef>> = BTreeMap::new();
    for item in &file.items {
        match item {
            Item::Fn(f) => {
                let def = fn_from_parts(&f.sig, &f.block, &f.attrs, None, schema);
                fns.entry(def.name.clone()).or_default().push(def);
            }
            Item::Impl(im) => collect_impl(&mut fns, im, schema),
            Item::Trait(t) => {
                for item in &t.items {
                    let syn::TraitItem::Fn(m) = item else { continue };
                    let empty = Block {
                        brace_token: Default::default(),
                        stmts: vec![],
                    };
                    let mut def =
                        fn_from_parts(&m.sig, m.default.as_ref().unwrap_or(&empty), &m.attrs, None, schema);
                    // A trait's own body is not the one an impl runs.
                    def.has_body = false;
                    def.is_tuple = false;
                    fns.entry(def.name.clone()).or_default().push(def);
                }
            }
            _ => {}
        }
    }
    fns
}

fn collect_impl(fns: &mut BTreeMap<String, Vec<FnDef>>, im: &ItemImpl, schema: &Schema) {
    let impl_ty = type_last_ident(&im.self_ty);
    for item in &im.items {
        let ImplItem::Fn(m) = item else { continue };
        let def = fn_from_parts(&m.sig, &m.block, &m.attrs, impl_ty.as_deref(), schema);
        fns.entry(def.name.clone()).or_default().push(def);
    }
}

fn fn_from_parts(
    sig: &syn::Signature,
    block: &Block,
    attrs: &[Attribute],
    impl_ty: Option<&str>,
    schema: &Schema,
) -> FnDef {
    let name = sig.ident.to_string();
    let inputs = &sig.inputs;
    let returns_schema = match &sig.output {
        syn::ReturnType::Type(_, ty) => match type_last_ident(ty).as_deref() {
            Some("Self") => impl_ty == Some(schema.name.as_str()),
            Some(t) => t == schema.name,
            None => false,
        },
        syn::ReturnType::Default => false,
    };
    let except = except_reason(attrs);
    let said = said(attrs);
    let mut subject = String::new();
    let mut params = Vec::new();
    let mut is_tuple = false;
    let mut takes = None;
    for input in inputs {
        match input {
            FnArg::Receiver(r) => {
                subject = "self".into();
                takes = Some(match (&r.reference, &r.mutability) {
                    (Some(_), Some(_)) => Takes::Mut,
                    (Some(_), None) => Takes::Shared,
                    // `self`, `mut self`, `self: Box<Self>`: taken whole
                    (None, _) => Takes::Owned,
                });
                if impl_ty == Some(schema.name.as_str()) {
                    is_tuple = true;
                }
            }
            FnArg::Typed(pat) => {
                let Pat::Ident(id) = &*pat.pat else { continue };
                let pname = id.ident.to_string();
                if type_last_ident(&pat.ty).as_deref() == Some(schema.name.as_str()) {
                    is_tuple = true;
                    subject = pname;
                    takes = Some(match &*pat.ty {
                        Type::Reference(r) if r.mutability.is_some() => Takes::Mut,
                        Type::Reference(_) => Takes::Shared,
                        _ => Takes::Owned,
                    });
                } else {
                    if subject.is_empty() {
                        subject = pname.clone();
                    }
                    params.push(pname);
                }
            }
        }
    }
    FnDef {
        name,
        subject,
        params,
        is_tuple,
        block: block.clone(),
        except,
        impl_ty: impl_ty.map(str::to_string),
        takes,
        said,
        has_body: true,
        returns_schema,
    }
}

/// `#[reads("why")]` or `#[writes(field, …, "why")]`. A claim with no reason is
/// not a claim: the walk ignores it, and the macro refuses it at build time.
fn said(attrs: &[Attribute]) -> Option<Said> {
    for attr in attrs {
        let Some(name) = attr.path().segments.last().map(|s| s.ident.to_string()) else {
            continue;
        };
        if name != "reads" && name != "writes" {
            continue;
        }
        let parser = Punctuated::<Expr, Token![,]>::parse_terminated;
        let Ok(args) = attr.parse_args_with(parser) else {
            continue;
        };
        let mut fields = BTreeSet::new();
        let mut reason = None;
        for arg in &args {
            match arg {
                Expr::Path(p) => fields.extend(p.path.get_ident().map(|i| i.to_string())),
                Expr::Lit(ExprLit { lit: Lit::Str(s), .. }) => reason = Some(s.value()),
                _ => return None,
            }
        }
        if reason.is_none_or(|r| r.trim().is_empty()) {
            return None;
        }
        return match name.as_str() {
            "reads" if fields.is_empty() => Some(Said::Reads),
            "writes" if !fields.is_empty() => Some(Said::Writes(fields)),
            _ => None,
        };
    }
    None
}

/// The one body that a call of `name` on the subject runs. Two bodies under
/// one name: which runs is not a fact about the name, so neither is followed.
fn find_tuple<'a>(fns: &'a BTreeMap<String, Vec<FnDef>>, name: &str) -> Option<&'a FnDef> {
    let mut bodies = fns.get(name)?.iter().filter(|d| d.is_tuple && d.has_body);
    let one = bodies.next()?;
    bodies.next().is_none().then_some(one)
}

fn find_slot<'a>(fns: &'a BTreeMap<String, Vec<FnDef>>, name: &str) -> Option<&'a FnDef> {
    fns.get(name)?.iter().find(|d| !d.is_tuple)
}

fn except_reason(attrs: &[Attribute]) -> Option<String> {
    for attr in attrs {
        if attr
            .path()
            .segments
            .last()
            .is_none_or(|s| s.ident != "except")
        {
            continue;
        }
        if let Ok(s) = attr.parse_args::<syn::LitStr>() {
            let v = s.value();
            if !v.trim().is_empty() {
                return Some(v);
            }
        }
    }
    None
}

fn type_last_ident(ty: &Type) -> Option<String> {
    match ty {
        Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
        Type::Reference(r) => type_last_ident(&r.elem),
        Type::Paren(p) => type_last_ident(&p.elem),
        _ => None,
    }
}

impl Engine<'_> {
    fn run(&self, def: &FnDef) -> Outcome<Observation> {
        self.exec_block(&def.block, ValueCtx::default(), def.name.clone(), true)
            .map(&mut |p| Observation {
                label: p.label,
                ctx: p.ctx,
                rewrites: p.rewrites,
            })
    }

    /// `ends_fn`: this block's last line is the fn's value. Only then is a
    /// trailing expression a return. The same line at the end of an `if` or a
    /// loop body in the middle of the fn is just the last thing that block does.
    fn exec_block(
        &self,
        block: &Block,
        ctx: ValueCtx,
        label: String,
        ends_fn: bool,
    ) -> Outcome<Path> {
        self.exec_seq(&block.stmts, ctx, label, ends_fn)
    }

    fn exec_seq(
        &self,
        stmts: &[Stmt],
        ctx: ValueCtx,
        label: String,
        ends_fn: bool,
    ) -> Outcome<Path> {
        let Some((head, tail)) = stmts.split_first() else {
            return Outcome::unit(Path::at(ctx, label, false));
        };
        // The rest of the block, on each path the first line leaves going on.
        // A path keeps the findings it made on the way.
        let rest = |p: Path| -> Outcome<Path> {
            if tail.is_empty() {
                return Outcome::unit(p);
            }
            let prior = p.rewrites;
            self.exec_seq(tail, p.ctx, p.label, ends_fn)
                .map(&mut |mut kid| {
                    let mut rewrites = prior.clone();
                    rewrites.merge(std::mem::take(&mut kid.rewrites));
                    kid.rewrites = rewrites;
                    kid
                })
        };
        let continue_with = |paths: Outcome<Path>| paths.then(&rest);

        match head {
            Stmt::Expr(expr, semi) => {
                let as_return = ends_fn && tail.is_empty() && semi.is_none();
                continue_with(self.exec_expr(expr, ctx, label, as_return))
            }
            Stmt::Local(local) => continue_with(self.exec_local(local, ctx, label)),
            // A macro in statement position is code the walk may not be able to read.
            Stmt::Macro(m) => {
                let mut scan = self.scan();
                scan.visit_macro(&m.mac);
                continue_with(Outcome::unit(Path::at(self.forget(ctx, &scan), label, false)))
            }
            _ => continue_with(Outcome::unit(Path::at(ctx, label, false))),
        }
    }

    fn exec_local(&self, local: &syn::Local, ctx: ValueCtx, label: String) -> Outcome<Path> {
        let Some(init) = &local.init else {
            return Outcome::unit(Path::at(ctx, label, false));
        };
        let pat = match &local.pat {
            Pat::Type(typed) => &*typed.pat,
            pat => pat,
        };
        let paths = if matches!(pat, Pat::Ident(id) if id.ident == self.subject) {
            // The subject itself is bound: every path the right-hand side takes.
            self.apply_value(&init.expr, ctx)
        } else if self.moves_away(&init.expr) {
            // `let r = send(m);`: it leaves here, as it is now.
            return Outcome::unit(Path::at(ctx, label, true));
        } else {
            // Something else is bound, but getting it may write the subject.
            match self.try_follow(called(&init.expr), ctx.clone()) {
                Some(paths) => paths,
                None => Outcome::unit(Path::at(self.unread(&init.expr, ctx), String::new(), false)),
            }
        };
        paths.map(&mut |mut p| {
            p.label = label.clone();
            p.done = false;
            p
        })
    }

    fn exec_if(
        &self,
        i: &syn::ExprIf,
        ctx: ValueCtx,
        label: String,
        as_return: bool,
    ) -> Outcome<Path> {
        // A test that is a literal runs as the literal says: the other branch
        // is not a path.
        if let Some(runs) = literal_bool(&i.cond) {
            let paths = if runs {
                self.exec_block(&i.then_branch, ctx, label, as_return)
            } else {
                match &i.else_branch {
                    Some((_, e)) => self.exec_expr(e, ctx, label, as_return),
                    None => Outcome::unit(Path::at(ctx, label, false)),
                }
            };
            return if as_return {
                paths.map(&mut |mut p| {
                    p.done = true;
                    p
                })
            } else {
                paths
            };
        }
        // The test itself may write (`if let Some(n) = m.name.take()`).
        let ctx = self.unread(&i.cond, ctx);
        let (mode, thens, elses) = self.cond_paths(&i.cond, ctx, &label);
        let entered = |side: Vec<(ValueCtx, String)>| -> Outcome<Path> {
            Outcome::fork(
                mode,
                side.into_iter().map(|(c, l)| Outcome::unit(Path::at(c, l, false))),
            )
        };
        let then_ps = entered(thens).then(&|p| {
            self.exec_block(&i.then_branch, p.ctx, p.label, as_return)
        });
        let else_ps = match &i.else_branch {
            Some((_, e)) => entered(elses).then(&|p| self.exec_expr(e, p.ctx, p.label, as_return)),
            None => entered(elses),
        };
        let both = Outcome::fork(mode, [then_ps, else_ps]);
        if as_return {
            both.map(&mut |mut p| {
                p.done = true;
                p
            })
        } else {
            both
        }
    }

    fn exec_expr(
        &self,
        expr: &Expr,
        ctx: ValueCtx,
        label: String,
        as_return: bool,
    ) -> Outcome<Path> {
        match expr {
            Expr::If(i) => self.exec_if(i, ctx, label, as_return),
            Expr::While(w) => match literal_bool(&w.cond) {
                // `while true` is a `loop`; `while false` is nothing at all.
                Some(true) => self.exec_loop(
                    Trips::Always,
                    &w.body,
                    loop_name(&w.label),
                    (ctx, label),
                    as_return,
                ),
                Some(false) => Outcome::unit(Path::at(ctx, label, as_return)),
                None => self.exec_loop(
                    Trips::While(&w.cond),
                    &w.body,
                    loop_name(&w.label),
                    (ctx, label),
                    as_return,
                ),
            },
            Expr::ForLoop(f) => match literal_range_enters(&f.expr) {
                // an empty literal range never enters; a non-empty one always does
                Some(false) => Outcome::unit(Path::at(ctx, label, as_return)),
                entered => self.exec_loop(
                    if entered == Some(true) {
                        Trips::AtLeastOnce
                    } else {
                        Trips::Maybe
                    },
                    &f.body,
                    loop_name(&f.label),
                    (self.unread(&f.expr, ctx), label),
                    as_return,
                ),
            },
            Expr::Match(m) => self.exec_match(m, ctx, label, as_return),
            Expr::Loop(l) => self.exec_loop(
                Trips::Always,
                &l.body,
                loop_name(&l.label),
                (ctx, label),
                as_return,
            ),
            Expr::Break(b) => Outcome::unit(Path {
                jump: Some(Jump::Break(jump_name(&b.label))),
                ..Path::at(ctx, label, false)
            }),
            Expr::Continue(c) => Outcome::unit(Path {
                jump: Some(Jump::Continue(jump_name(&c.label))),
                ..Path::at(ctx, label, false)
            }),
            Expr::Block(b) => {
                let ps = self.exec_block(&b.block, ctx, label, as_return);
                if as_return {
                    ps.map(&mut |mut p| {
                        p.done = true;
                        p
                    })
                } else {
                    ps
                }
            }
            Expr::Return(r) => match &r.expr {
                Some(e) => self.apply_value(e, ctx).map(&mut |mut p| {
                    p.label = label.clone();
                    p.done = true;
                    p
                }),
                None => Outcome::unit(Path::at(ctx, label, true)),
            },
            Expr::Assign(a) => {
                let ps = self.exec_assign(a, ctx, label);
                if as_return {
                    ps.map(&mut |mut p| {
                        p.done = true;
                        p
                    })
                } else {
                    ps
                }
            }
            _ => {
                // Handed away whole: it leaves here, as it is now.
                if !as_return && self.moves_away(expr) {
                    return Outcome::unit(Path::at(ctx, label, true));
                }
                self.apply_value(expr, ctx).map(&mut |mut p| {
                    p.label = label.clone();
                    if as_return {
                        p.done = true;
                    }
                    p
                })
            }
        }
    }

    /// The subject is moved into a call the walk does not follow (`send(m)`,
    /// `drop(m)`, `v.push(m)`): it leaves this fn, and cannot be used after.
    /// So what leaves is the photo just before — scored as an ending, not
    /// forgotten. A call that is followed says what happens itself.
    fn moves_away(&self, expr: &Expr) -> bool {
        let followed = called_name(called(expr)).is_some_and(|name| {
            (find_tuple(self.fns, &name).is_some() && call_touches_subject(called(expr), self.subject))
                || find_ctor(self.fns, &name).is_some()
        });
        if followed {
            return false;
        }
        let mut moves = Moves {
            subject: self.subject,
            found: false,
        };
        moves.visit_expr(expr);
        moves.found
    }

    /// A `match` in statement position: an `if` with more arms. Each arm is a
    /// path. A string pattern on a Schema field narrows as a test does (`Must`),
    /// and what it takes is gone for the arms below — unless a guard lets the
    /// arm decline (making the fork `May`). An unread scrutinee is `May`.
    fn exec_match(
        &self,
        m: &syn::ExprMatch,
        ctx: ValueCtx,
        label: String,
        as_return: bool,
    ) -> Outcome<Path> {
        let ctx = self.unread(&m.expr, ctx);
        let field = resolve_field(&m.expr, Some(self.subject), &BTreeMap::new())
            .filter(|f| self.has_field(f));
        let has_guard = m.arms.iter().any(|a| a.guard.is_some());
        let mode = if field.is_some() && !has_guard {
            Mode::Must
        } else {
            Mode::May
        };
        // What no arm above has taken. `None`: nothing is left to match.
        let mut left = Some(ctx);
        let mut arms_out = Vec::new();
        for (i, arm) in m.arms.iter().enumerate() {
            let Some(open) = left.clone() else { break };
            // One path per value the pattern names: `"hi" | "bye"` is two.
            let enters = match (&field, pat_str_lits(&arm.pat)) {
                (Some(field), Some(lits)) => {
                    let (hit, miss) = narrow(open, field, &lits);
                    if arm.guard.is_none() {
                        left = miss;
                    }
                    hit
                }
                _ => {
                    if arm.guard.is_none() && matches!(arm.pat, Pat::Wild(_) | Pat::Ident(_)) {
                        left = None;
                    }
                    vec![open]
                }
            };
            let many = enters.len() > 1;
            for (j, mut ctx) in enters.into_iter().enumerate() {
                if let Some((_, guard)) = &arm.guard {
                    ctx = self.unread(guard, ctx);
                }
                let at = if many {
                    format!("{label}.arm{i}.{j}")
                } else {
                    format!("{label}.arm{i}")
                };
                arms_out.push(self.exec_expr(&arm.body, ctx, at, as_return));
            }
        }
        Outcome::fork(mode, arms_out)
    }

    /// Path split, for a loop. A trip round the body is one more branch (`Must`
    /// when the condition reads a Schema field, `May` when unread). Back-edges
    /// to an active loop head yield `Empty`. Past `LOOP_PHOTOS`, only fields
    /// the loop body can write are forgotten.
    fn exec_loop(
        &self,
        trips: Trips<'_>,
        body: &Block,
        name: Option<String>,
        (ctx, label): (ValueCtx, String),
        ends_fn: bool,
    ) -> Outcome<Path> {
        let inside = format!("{label}.loop");
        let mut body_scan = self.scan();
        body_scan.visit_block(body);

        // For `AtLeastOnce`, only the entry is forced through the body; what
        // comes back to the top afterwards may leave, like `Maybe`.
        let entered = std::cell::Cell::new(false);
        let trip = |top: Path| -> Outcome<Trip<Path>> {
            let first = !entered.replace(true);
            let (mode, stay, leave) = match trips {
                Trips::While(cond) => {
                    self.cond_paths(cond, self.unread(cond, top.ctx.clone()), &top.label)
                }
                Trips::Maybe => (
                    Mode::May,
                    vec![(top.ctx.clone(), String::new())],
                    vec![(top.ctx.clone(), String::new())],
                ),
                Trips::AtLeastOnce if first => (
                    Mode::Must,
                    vec![(top.ctx.clone(), String::new())],
                    vec![],
                ),
                Trips::AtLeastOnce => (
                    Mode::May,
                    vec![(top.ctx.clone(), String::new())],
                    vec![(top.ctx.clone(), String::new())],
                ),
                Trips::Always => (Mode::Must, vec![(top.ctx.clone(), String::new())], vec![]),
            };
            let mut branches = Vec::new();
            for (ctx, _) in leave {
                branches.push(Outcome::unit(Trip::Out(Path {
                    rewrites: top.rewrites.clone(),
                    ..Path::at(ctx, top.label.clone(), false)
                })));
            }
            for (ctx, _) in stay {
                let body_out = self
                    .exec_seq(&body.stmts, ctx, inside.clone(), false)
                    .map(&mut |mut p| {
                        let mut rewrites = top.rewrites.clone();
                        add_new(&mut rewrites, std::mem::take(&mut p.rewrites));
                        p.rewrites = rewrites;
                        match p.jump.take() {
                            Some(jump) if !jump.is_for(&name) => {
                                // It names a loop further out. Carry it there.
                                p.jump = Some(jump);
                                Trip::Out(p)
                            }
                            Some(Jump::Break(_)) => Trip::Out(p),
                            None if p.done => Trip::Out(p),
                            Some(Jump::Continue(_)) | None => {
                                p.label = inside.clone();
                                Trip::Again(p)
                            }
                        }
                    });
                branches.push(body_out);
            }
            Outcome::fork(mode, branches)
        };
        // Past the cap: forget ONLY fields the loop body can write — untouched
        // fields set before the loop stay known.
        let widen = |top: Path| -> Path {
            Path {
                rewrites: top.rewrites,
                ..Path::at(self.forget(top.ctx, &body_scan), inside.clone(), false)
            }
        };
        let key = |p: &Path| TopKey(p.ctx.clone(), p.rewrites.findings.clone());
        let out = star_outcome(Path::at(ctx, label, false), &key, &trip, LOOP_PHOTOS, &widen);

        if ends_fn {
            out.map(&mut |mut p| {
                if p.jump.is_none() {
                    p.done = true;
                }
                p
            })
        } else {
            out
        }
    }

    fn exec_assign(&self, a: &syn::ExprAssign, ctx: ValueCtx, label: String) -> Outcome<Path> {
        if let Expr::Field(f) = &*a.left {
            if is_subject(&f.base, self.subject) {
                let name = member_name(&f.member);
                if self.has_field(&name) {
                    return self
                        .observe_write(&name, &a.right, ctx)
                        .map(&mut |(pre, write)| {
                            let rewrites =
                                eval_rewrites(self.schema, &pre, &name, &write, Some(&label));
                            // The right-hand side may write too (`m.a = m.b.take()`).
                            // That lands first; then this write does.
                            let after = self.unread(&a.right, pre).put(&name, write);
                            Path {
                                rewrites,
                                ..Path::at(after, label.clone(), false)
                            }
                        });
                }
            }
        }
        if is_subject(&a.left, self.subject) {
            return self.apply_value(&a.right, ctx).map(&mut |mut p| {
                p.label = label.clone();
                p.done = false;
                p
            });
        }
        // Some other place: a member deeper than a field, an index, or not the
        // subject at all. The walk does not model it, so it does not keep it.
        let mut scan = self.scan();
        scan.visit_expr_assign(a);
        Outcome::unit(Path::at(self.forget(ctx, &scan), label, false))
    }

    fn apply_value(&self, whole: &Expr, ctx: ValueCtx) -> Outcome<Path> {
        let expr = called(whole);
        if is_default(expr) {
            return Outcome::unit(Path::at(self.forget_all(ctx), String::new(), false));
        }
        if let Expr::Struct(s) = expr {
            return Outcome::unit(Path::at(self.apply_struct(s, ctx), String::new(), false));
        }
        if let Some(ps) = self
            .try_follow(expr, ctx.clone())
            .or_else(|| self.follow_ctor(expr))
        {
            return ps.map(&mut |mut p| {
                p.done = false;
                p
            });
        }
        Outcome::unit(Path::at(self.unread(whole, ctx), String::new(), false))
    }

    /// `Msg::new("hi", None)`: follow the constructor, with each parameter
    /// bound to what it was given. What it returns is a new value: the photo
    /// starts from nothing known.
    fn follow_ctor(&self, expr: &Expr) -> Option<Outcome<Path>> {
        if self.depth >= FOLLOW_DEPTH {
            return None;
        }
        let Expr::Call(c) = expr else { return None };
        let def = find_ctor(self.fns, &path_last(&c.func)?)?;
        if def.params.len() != c.args.len() {
            return None;
        }
        let vals = def
            .params
            .iter()
            .cloned()
            .zip(c.args.iter().map(|arg| fact_with(arg, &self.vals)))
            .collect();
        // What it returns is the value it binds and builds, or what its last line builds.
        let subject = def
            .block
            .stmts
            .iter()
            .find_map(|stmt| match stmt {
                Stmt::Local(local) => bound_name(local, self.schema).map(|(name, _)| name),
                _ => None,
            })
            .unwrap_or_else(|| "__value".into());
        let inner = Engine {
            schema: self.schema,
            fns: self.fns,
            subject: &subject,
            depth: self.depth + 1,
            vals,
            self_is_schema: def.impl_ty.as_deref() == Some(self.schema.name.as_str()),
        };
        Some(inner.exec_block(&def.block, ValueCtx::default(), def.name.clone(), true))
    }

    /// A write is Observe of the RHS at this field (slot follow).
    fn observe_write(
        &self,
        field: &str,
        expr: &Expr,
        ctx: ValueCtx,
    ) -> Outcome<(ValueCtx, Fact)> {
        Slot {
            schema: self.schema,
            fns: self.fns,
            field,
            binds: BTreeMap::new(),
            tuple_subject: Some(self.subject),
            depth: self.depth,
            vals: &self.vals,
        }
        .observe(expr, ctx)
    }

    fn try_follow(&self, expr: &Expr, ctx: ValueCtx) -> Option<Outcome<Path>> {
        if self.depth >= FOLLOW_DEPTH {
            return None;
        }
        let name = called_name(expr)?;
        let def = find_tuple(self.fns, &name)?;
        if !call_touches_subject(expr, self.subject) {
            return None;
        }
        let inner = Engine {
            schema: self.schema,
            fns: self.fns,
            subject: &def.subject,
            depth: self.depth + 1,
            vals: BTreeMap::new(),
            self_is_schema: def.impl_ty.as_deref() == Some(self.schema.name.as_str()),
        };
        Some(inner.exec_block(&def.block, ctx, def.name.clone(), true))
    }

    fn cond_paths(
        &self,
        cond: &Expr,
        ctx: ValueCtx,
        label: &str,
    ) -> (Mode, Vec<(ValueCtx, String)>, Vec<(ValueCtx, String)>) {
        match parse_cond(cond, Some(self.subject), &BTreeMap::new()) {
            Some(c) if self.cond_known(&c) => {
                let (t, e) = self.split_cond(&c, ctx, label);
                (Mode::Must, t, e)
            }
            _ => (
                Mode::May,
                vec![(ctx.clone(), format!("{label}.then"))],
                vec![(ctx, format!("{label}.else"))],
            ),
        }
    }

    fn cond_known(&self, cond: &Cond) -> bool {
        match cond {
            Cond::Eq { field, .. } | Cond::In { field, .. } => self.has_field(field),
            Cond::And(a, b) | Cond::Or(a, b) => self.cond_known(a) && self.cond_known(b),
        }
    }

    fn split_cond(&self, cond: &Cond, ctx: ValueCtx, label: &str) -> CondSplit {
        split_cond(cond, ctx, label)
    }

    fn apply_struct(&self, s: &syn::ExprStruct, mut ctx: ValueCtx) -> ValueCtx {
        let Some(seg) = s.path.segments.last() else {
            return ctx;
        };
        if seg.ident != self.schema.name && !(seg.ident == "Self" && self.self_is_schema) {
            return ctx;
        }
        // A struct literal is a new value. Only `..m`, from the subject itself,
        // keeps what was known of the names it does not list.
        if !s.rest.as_ref().is_some_and(|base| is_subject(base, self.subject)) {
            ctx = self.forget_all(ctx);
        }
        for field in &s.fields {
            let Member::Named(id) = &field.member else {
                continue;
            };
            let name = id.to_string();
            if self.has_field(&name) {
                ctx = ctx.put(&name, fact_with(&field.expr, &self.vals));
            }
        }
        ctx
    }

    /// Nothing is known of any field: not its value, not whether it is there.
    fn forget_all(&self, ctx: ValueCtx) -> ValueCtx {
        self.schema
            .fields
            .iter()
            .fold(ctx, |c, f| c.forget(&f.name))
    }

    /// What the walk cannot read, it forgets. `expr` is something the walk
    /// does not follow; whatever it could write of the subject is no longer
    /// known afterwards. Skipping it would keep a photo of a value that may be
    /// gone.
    fn unread(&self, expr: &Expr, ctx: ValueCtx) -> ValueCtx {
        let mut scan = self.scan();
        scan.visit_expr(expr);
        self.forget(ctx, &scan)
    }

    fn scan(&self) -> Scan<'_> {
        Scan {
            calls: Some((self.fns, self.schema.name.as_str())),
            ..Scan::of(self.subject)
        }
    }

    fn forget(&self, ctx: ValueCtx, scan: &Scan<'_>) -> ValueCtx {
        self.schema
            .fields
            .iter()
            .filter(|f| scan.all || scan.fields.contains(&f.name))
            .fold(ctx, |c, f| c.forget(&f.name))
    }

    fn has_field(&self, name: &str) -> bool {
        self.schema.fields.iter().any(|f| f.name == name)
    }
}

/// Observe one field's RHS: peel, bind params to Schema fields, split matches.
struct Slot<'a> {
    schema: &'a Schema,
    fns: &'a BTreeMap<String, Vec<FnDef>>,
    field: &'a str,
    binds: BTreeMap<String, String>,
    tuple_subject: Option<&'a str>,
    depth: usize,
    /// What a parameter of a followed constructor was given.
    vals: &'a BTreeMap<String, Fact>,
}

impl Slot<'_> {
    fn observe(&self, expr: &Expr, ctx: ValueCtx) -> Outcome<(ValueCtx, Fact)> {
        let expr = peel(expr);
        if let Some((_, ident, body)) = as_map_closure(expr) {
            let mut binds = self.binds.clone();
            binds.insert(ident, self.field.to_string());
            return Slot {
                schema: self.schema,
                fns: self.fns,
                field: self.field,
                binds,
                tuple_subject: self.tuple_subject,
                depth: self.depth,
                vals: self.vals,
            }
            .observe(body, ctx);
        }
        if let Some(inner) = unwrap_ctor(expr) {
            // Wrapped in `Some`, it is there — whatever it is.
            return self
                .observe(inner, ctx)
                .map(&mut |(c, fact)| (c, there(fact)));
        }
        match expr {
            Expr::Match(m) => self.observe_match(m, ctx),
            Expr::If(i) => self.observe_if(i, ctx),
            Expr::Return(r) => match &r.expr {
                Some(e) => self.observe(e, ctx),
                None => Outcome::unit((ctx, Fact::Unobserved)),
            },
            Expr::Block(b) => self.observe_block(&b.block, ctx),
            _ => {
                if let Some(ps) = self.follow(expr, ctx.clone()) {
                    return ps;
                }
                if let Some(f) = resolve_field(expr, self.tuple_subject, &self.binds) {
                    return Outcome::unit((ctx.clone(), fact_of_ctx(&ctx, &f)));
                }
                Outcome::unit((ctx, fact_with(expr, self.vals)))
            }
        }
    }

    fn observe_block(&self, block: &Block, ctx: ValueCtx) -> Outcome<(ValueCtx, Fact)> {
        self.observe_stmts(&block.stmts, ctx)
    }

    fn observe_stmts(&self, stmts: &[Stmt], ctx: ValueCtx) -> Outcome<(ValueCtx, Fact)> {
        if let Some((i, rest)) = leading_if_return(stmts) {
            let (mode, thens, elses) = self.cond_split(&i.cond, ctx);
            let mut arms = Vec::new();
            for (c, _) in thens {
                arms.push(self.observe_block(&i.then_branch, c));
            }
            for (c, _) in elses {
                arms.push(self.observe_stmts(rest, c));
            }
            return Outcome::fork(mode, arms);
        }
        match stmts {
            [] => Outcome::unit((ctx, Fact::Unobserved)),
            [only] => self.observe_stmt(only, ctx),
            [Stmt::Local(_), tail @ ..] => self.observe_stmts(tail, ctx),
            [head, ..] => self.observe_stmt(head, ctx),
        }
    }

    fn observe_stmt(&self, stmt: &Stmt, ctx: ValueCtx) -> Outcome<(ValueCtx, Fact)> {
        match stmt {
            Stmt::Expr(e, _) => self.observe(e, ctx),
            _ => Outcome::unit((ctx, Fact::Unobserved)),
        }
    }

    fn observe_if(&self, i: &syn::ExprIf, ctx: ValueCtx) -> Outcome<(ValueCtx, Fact)> {
        if let Some(runs) = literal_bool(&i.cond) {
            return if runs {
                self.observe_block(&i.then_branch, ctx)
            } else {
                match &i.else_branch {
                    Some((_, e)) => self.observe(e, ctx),
                    None => Outcome::unit((ctx, Fact::Unobserved)),
                }
            };
        }
        let (mode, thens, elses) = self.cond_split(&i.cond, ctx);
        let mut arms = Vec::new();
        for (c, _) in thens {
            arms.push(self.observe_block(&i.then_branch, c));
        }
        match &i.else_branch {
            Some((_, e)) => {
                for (c, _) in elses {
                    arms.push(self.observe(e, c));
                }
            }
            None => {
                for (c, _) in elses {
                    arms.push(Outcome::unit((c, Fact::Unobserved)));
                }
            }
        }
        Outcome::fork(mode, arms)
    }

    fn observe_match(&self, m: &syn::ExprMatch, ctx: ValueCtx) -> Outcome<(ValueCtx, Fact)> {
        let resolved = resolve_field(&m.expr, self.tuple_subject, &self.binds);
        let known_field = resolved
            .as_deref()
            .is_some_and(|f| self.schema.fields.iter().any(|sf| sf.name == f));
        let field = resolved.unwrap_or_else(|| self.field.to_string());
        let mode = if known_field && m.arms.iter().all(|a| a.guard.is_none()) {
            Mode::Must
        } else {
            Mode::May
        };
        let covered: Vec<String> = m
            .arms
            .iter()
            .filter_map(|a| pat_str_lits(&a.pat))
            .flatten()
            .collect();
        let mut arms = Vec::new();
        for arm in &m.arms {
            if pat_is_multiple(&arm.pat) {
                arms.push(Outcome::unit((ctx.clone(), Fact::Unobserved)));
                continue;
            }
            if let Some(lits) = pat_str_lits(&arm.pat) {
                for lit in lits {
                    let c = ctx.clone().lit(&field, lit);
                    arms.push(self.observe(&arm.body, c));
                }
                continue;
            }
            if let Some(id) = pat_ident(&arm.pat) {
                let mut binds = self.binds.clone();
                binds.insert(id, field.clone());
                let pre = covered
                    .iter()
                    .fold(ctx.clone(), |c, l| c.exclude(&field, l));
                arms.push(
                    Slot {
                        schema: self.schema,
                        fns: self.fns,
                        field: self.field,
                        binds,
                        tuple_subject: self.tuple_subject,
                        depth: self.depth,
                        vals: self.vals,
                    }
                    .observe(&arm.body, pre),
                );
                continue;
            }
            arms.push(Outcome::unit((ctx.clone(), Fact::Unobserved)));
        }
        if arms.is_empty() {
            Outcome::unit((ctx, Fact::Unobserved))
        } else {
            Outcome::fork(mode, arms)
        }
    }

    fn cond_split(
        &self,
        cond: &Expr,
        ctx: ValueCtx,
    ) -> (Mode, Vec<(ValueCtx, String)>, Vec<(ValueCtx, String)>) {
        match parse_cond(cond, self.tuple_subject, &self.binds) {
            Some(c) if cond_fields_known(&c, self.schema) => {
                let (t, e) = split_cond(&c, ctx, "slot");
                (Mode::Must, t, e)
            }
            _ => (
                Mode::May,
                vec![(ctx.clone(), "then".into())],
                vec![(ctx, "else".into())],
            ),
        }
    }

    fn follow(&self, expr: &Expr, ctx: ValueCtx) -> Option<Outcome<(ValueCtx, Fact)>> {
        if self.depth >= FOLLOW_DEPTH {
            return None;
        }
        let name = called_name(expr)?;
        let def = find_slot(self.fns, &name)?;
        let binds = bind_call(def, expr, self);
        Some(
            Slot {
                schema: self.schema,
                fns: self.fns,
                field: self.field,
                binds,
                tuple_subject: None,
                depth: self.depth + 1,
                vals: self.vals,
            }
            .observe_block(&def.block, ctx),
        )
    }
}

fn bind_call(def: &FnDef, expr: &Expr, slot: &Slot<'_>) -> BTreeMap<String, String> {
    let mut binds = BTreeMap::new();
    match peel(expr) {
        Expr::MethodCall(m) => {
            binds.insert(def.subject.clone(), slot.field.to_string());
            for (p, a) in def.params.iter().zip(&m.args) {
                if let Some(f) = resolve_field(a, slot.tuple_subject, &slot.binds) {
                    binds.insert(p.clone(), f);
                }
            }
        }
        Expr::Call(c) => {
            for (p, a) in def.params.iter().zip(&c.args) {
                if let Some(f) = resolve_field(a, slot.tuple_subject, &slot.binds) {
                    binds.insert(p.clone(), f);
                }
            }
        }
        _ => {}
    }
    binds
}

fn as_map_closure(expr: &Expr) -> Option<(&Expr, String, &Expr)> {
    let Expr::MethodCall(m) = peel(expr) else {
        return None;
    };
    if m.method != "map" {
        return None;
    }
    let Expr::Closure(c) = peel(m.args.first()?) else {
        return None;
    };
    let Pat::Ident(id) = c.inputs.first()? else {
        return None;
    };
    Some((&m.receiver, id.ident.to_string(), &c.body))
}

fn unwrap_ctor(expr: &Expr) -> Option<&Expr> {
    let Expr::Call(c) = peel(expr) else {
        return None;
    };
    match path_last(&c.func).as_deref() {
        Some("Some") | Some("Single") => c.args.first(),
        _ => None,
    }
}

fn leading_if_return(stmts: &[Stmt]) -> Option<(&syn::ExprIf, &[Stmt])> {
    let (head, rest) = stmts.split_first()?;
    let Stmt::Expr(expr, _) = head else {
        return None;
    };
    let Expr::If(i) = peel(expr) else {
        return None;
    };
    if i.else_branch.is_some() {
        return None;
    }
    if !block_returns(&i.then_branch) {
        return None;
    }
    Some((i, rest))
}

fn block_returns(block: &Block) -> bool {
    block.stmts.iter().any(|s| {
        let Stmt::Expr(e, _) = s else {
            return false;
        };
        matches!(peel(e), Expr::Return(_))
    })
}

fn pat_is_multiple(pat: &Pat) -> bool {
    match pat {
        Pat::TupleStruct(t) => t
            .path
            .segments
            .last()
            .is_some_and(|s| s.ident == "Multiple"),
        _ => false,
    }
}

fn pat_ident(pat: &Pat) -> Option<String> {
    match pat {
        Pat::Ident(id) => Some(id.ident.to_string()),
        Pat::Reference(r) => pat_ident(&r.pat),
        Pat::TupleStruct(t) => {
            let last = t.path.segments.last()?.ident.to_string();
            if last != "Some" && last != "Single" {
                return None;
            }
            pat_ident(t.elems.first()?)
        }
        _ => None,
    }
}

fn fact_of_ctx(ctx: &ValueCtx, field: &str) -> Fact {
    slot_fact(ctx.read(field).clone())
}

/// A value that is known to be there, even when the walk could not read it.
fn there(fact: Fact) -> Fact {
    match fact {
        Fact::Unobserved => Fact::Unknown,
        fact => fact,
    }
}

fn slot_fact(slot: PhotoSlot) -> Fact {
    match slot {
        PhotoSlot::Unseen(_) => Fact::Unobserved,
        PhotoSlot::Absent => Fact::Absent,
        PhotoSlot::Present(Partial::Scalar(Atom::Str(s))) => Fact::Lit(s),
        PhotoSlot::Present(Partial::Scalar(Atom::Num(n))) => Fact::Num(n),
        // A `Fact` is what Unfold reads off Rust source, and it reads strings.
        // It has no name for another kind of scalar, so that stays Unknown.
        PhotoSlot::Present(Partial::Scalar(_)) | PhotoSlot::Present(Partial::Unseen(_)) => {
            Fact::Unknown
        }
        PhotoSlot::Present(Partial::List(xs)) => {
            Fact::Array(xs.into_iter().map(slot_fact).collect())
        }
        PhotoSlot::Present(Partial::Object(obj)) => Fact::Record(
            obj.fields
                .into_iter()
                .map(|(k, v)| (k, slot_fact(v)))
                .collect(),
        ),
    }
}

fn cond_fields_known(cond: &Cond, schema: &Schema) -> bool {
    match cond {
        Cond::Eq { field, .. } | Cond::In { field, .. } => {
            schema.fields.iter().any(|f| f.name == *field)
        }
        Cond::And(a, b) | Cond::Or(a, b) => {
            cond_fields_known(a, schema) && cond_fields_known(b, schema)
        }
    }
}

/// A test **narrows** the photo; it does not overwrite it. Each branch sees
/// what was already known *and* what the test adds: `(the paths where it
/// holds, the path where it does not)`. A test that names several values
/// splits the path: one path per value. Where a branch cannot be true, there
/// is no path for it.
fn narrow(ctx: ValueCtx, field: &str, lits: &[String]) -> (Vec<ValueCtx>, Option<ValueCtx>) {
    // One path per value; no value left is no path at all.
    let holding = |ctx: ValueCtx, values: Vec<String>| -> Vec<ValueCtx> {
        values.into_iter().map(|v| ctx.clone().lit(field, v)).collect()
    };
    let without = |ctx: ValueCtx| lits.iter().fold(ctx, |c, l| c.exclude(field, l));
    match ctx.read(field).clone() {
        // The photo already answers the test: one branch runs.
        PhotoSlot::Present(Partial::Scalar(atom)) if lits.iter().any(|l| atom.is_str(l)) => {
            (vec![ctx], None)
        }
        PhotoSlot::Present(Partial::Scalar(_)) | PhotoSlot::Absent => (vec![], Some(ctx)),
        // Unseen (or Present-but-unseen): the test is all that is known, less
        // what an earlier `else` on this path already ruled out.
        PhotoSlot::Unseen(ruled_out) | PhotoSlot::Present(Partial::Unseen(ruled_out)) => {
            let open = lits
                .iter()
                .filter(|l| !ruled_out.contains(*l))
                .cloned()
                .collect();
            (holding(ctx.clone(), open), Some(without(ctx)))
        }
        // Not a scalar: the walk cannot compare it.
        PhotoSlot::Present(Partial::List(_) | Partial::Object(_)) => {
            (holding(ctx.clone(), lits.to_vec()), Some(without(ctx)))
        }
    }
}

/// The label of one `then` path: which value the test bound, when it bound
/// one of several.
fn then_label(label: &str, field: &str, test: &str, ctx: &ValueCtx, many: bool) -> String {
    match ctx.read(field) {
        PhotoSlot::Present(Partial::Scalar(v)) if many => format!("{label}.then[{field}=={v:?}]"),
        _ => format!("{label}.then[{test}]"),
    }
}

fn split_cond(cond: &Cond, ctx: ValueCtx, label: &str) -> CondSplit {
    match cond {
        Cond::Eq { field, lit } => {
            let (then, other) = narrow(ctx, field, std::slice::from_ref(lit));
            (
                then.into_iter()
                    .map(|c| (c, format!("{label}.then[{field}=={lit}]")))
                    .collect(),
                other
                    .map(|c| (c, format!("{label}.else[{field}=={lit}]")))
                    .into_iter()
                    .collect(),
            )
        }
        Cond::In { field, lits } => {
            let (then, other) = narrow(ctx, field, lits);
            let many = then.len() > 1;
            let test = format!("{field} in {lits:?}");
            (
                then.into_iter()
                    .map(|c| {
                        let l = then_label(label, field, &test, &c, many);
                        (c, l)
                    })
                    .collect(),
                other
                    .map(|c| (c, format!("{label}.else[{field} in {lits:?}]")))
                    .into_iter()
                    .collect(),
            )
        }
        Cond::And(left, right) => {
            let (l_then, l_else) = split_cond(left, ctx, label);
            let mut thens = Vec::new();
            let mut elses = l_else;
            for (c, l) in l_then {
                let (r_then, r_else) = split_cond(right, c, &l);
                thens.extend(r_then);
                elses.extend(r_else);
            }
            (thens, elses)
        }
        Cond::Or(left, right) => {
            let (l_then, l_else) = split_cond(left, ctx, label);
            let mut thens = l_then;
            let mut elses = Vec::new();
            for (c, l) in l_else {
                let (r_then, r_else) = split_cond(right, c, &l);
                thens.extend(r_then);
                elses.extend(r_else);
            }
            (thens, elses)
        }
    }
}

fn peel(expr: &Expr) -> &Expr {
    match expr {
        Expr::Paren(p) => peel(&p.expr),
        Expr::Reference(r) => peel(&r.expr),
        Expr::Unary(u) if matches!(u.op, syn::UnOp::Deref(_)) => peel(&u.expr),
        Expr::MethodCall(m)
            if matches!(
                m.method.to_string().as_str(),
                "into"
                    | "to_string"
                    | "to_owned"
                    | "clone"
                    | "as_deref"
                    | "as_str"
                    | "as_ref"
                    | "take"
            ) =>
        {
            peel(&m.receiver)
        }
        Expr::Call(c)
            if matches!(
                path_ident_last(&c.func).as_deref(),
                Some("from") | Some("new")
            ) && c.args.len() == 1 =>
        {
            peel(&c.args[0])
        }
        _ => expr,
    }
}

fn path_ident_last(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
        Expr::Paren(p) => path_ident_last(&p.expr),
        _ => None,
    }
}

fn is_subject(expr: &Expr, subject: &str) -> bool {
    match peel(expr) {
        Expr::Path(p) => p.path.get_ident().is_some_and(|i| i == subject),
        _ => false,
    }
}

fn member_name(m: &Member) -> String {
    match m {
        Member::Named(id) => id.to_string(),
        Member::Unnamed(i) => i.index.to_string(),
    }
}

fn field_access(expr: &Expr, subject: &str) -> Option<String> {
    match peel(expr) {
        Expr::Field(f) if is_subject(&f.base, subject) => Some(member_name(&f.member)),
        _ => None,
    }
}

fn lit_str(expr: &Expr) -> Option<String> {
    match peel(expr) {
        Expr::Lit(ExprLit {
            lit: Lit::Str(s), ..
        }) => Some(s.value()),
        _ => None,
    }
}

type CondSplit = (Vec<(ValueCtx, String)>, Vec<(ValueCtx, String)>);

enum Cond {
    Eq { field: String, lit: String },
    In { field: String, lits: Vec<String> },
    And(Box<Cond>, Box<Cond>),
    Or(Box<Cond>, Box<Cond>),
}

fn parse_cond(
    cond: &Expr,
    tuple_subject: Option<&str>,
    binds: &BTreeMap<String, String>,
) -> Option<Cond> {
    let cond = peel(cond);
    if let Expr::Binary(b) = cond {
        if matches!(b.op, BinOp::And(_)) {
            return Some(Cond::And(
                Box::new(parse_cond(&b.left, tuple_subject, binds)?),
                Box::new(parse_cond(&b.right, tuple_subject, binds)?),
            ));
        }
        if matches!(b.op, BinOp::Or(_)) {
            return Some(Cond::Or(
                Box::new(parse_cond(&b.left, tuple_subject, binds)?),
                Box::new(parse_cond(&b.right, tuple_subject, binds)?),
            ));
        }
    }
    if let Some((field, lit)) = eq_field_lit(cond, tuple_subject, binds) {
        return Some(Cond::Eq { field, lit });
    }
    if let Some((field, lits)) = matches_field_lits(cond, tuple_subject, binds) {
        return Some(Cond::In { field, lits });
    }
    None
}

fn resolve_field(
    expr: &Expr,
    tuple_subject: Option<&str>,
    binds: &BTreeMap<String, String>,
) -> Option<String> {
    if let Some(sub) = tuple_subject {
        if let Some(f) = field_access(expr, sub) {
            return Some(f);
        }
    }
    match peel(expr) {
        Expr::Path(p) => binds.get(&p.path.get_ident()?.to_string()).cloned(),
        _ => None,
    }
}

fn eq_field_lit(
    cond: &Expr,
    tuple_subject: Option<&str>,
    binds: &BTreeMap<String, String>,
) -> Option<(String, String)> {
    let Expr::Binary(b) = peel(cond) else {
        return None;
    };
    if !matches!(b.op, BinOp::Eq(_)) {
        return None;
    }
    if let Some(f) = resolve_field(&b.left, tuple_subject, binds) {
        return Some((f, lit_str(&b.right)?));
    }
    if let Some(f) = resolve_field(&b.right, tuple_subject, binds) {
        return Some((f, lit_str(&b.left)?));
    }
    None
}

fn matches_field_lits(
    cond: &Expr,
    tuple_subject: Option<&str>,
    binds: &BTreeMap<String, String>,
) -> Option<(String, Vec<String>)> {
    let Expr::Macro(m) = peel(cond) else {
        return None;
    };
    if !m.mac.path.is_ident("matches") {
        return None;
    }
    let parsed: MatchesArgs = syn::parse2(m.mac.tokens.clone()).ok()?;
    let field = resolve_field(&parsed.expr, tuple_subject, binds)?;
    let lits = match pat_str_lits(&parsed.pat) {
        Some(lits) if !lits.is_empty() => lits,
        _ => parsed.guard_lits?,
    };
    if lits.is_empty() {
        return None;
    }
    Some((field, lits))
}

struct MatchesArgs {
    expr: Expr,
    pat: Pat,
    guard_lits: Option<Vec<String>>,
}

impl syn::parse::Parse for MatchesArgs {
    fn parse(input: syn::parse::ParseStream) -> syn::Result<Self> {
        let expr: Expr = input.parse()?;
        input.parse::<Token![,]>()?;
        let pat = Pat::parse_multi(input)?;
        let guard_lits = if input.peek(Token![if]) {
            input.parse::<Token![if]>()?;
            let guard: Expr = input.parse()?;
            Some(
                eq_str_lits(&guard)
                    .ok_or_else(|| input.error("expected matches! guard `x == \"…\"`"))?,
            )
        } else {
            None
        };
        let _ = input.parse::<Token![,]>();
        Ok(MatchesArgs {
            expr,
            pat,
            guard_lits,
        })
    }
}

fn eq_str_lits(expr: &Expr) -> Option<Vec<String>> {
    let Expr::Binary(b) = peel(expr) else {
        return None;
    };
    if !matches!(b.op, BinOp::Eq(_)) {
        return None;
    }
    lit_str(&b.left)
        .or_else(|| lit_str(&b.right))
        .map(|s| vec![s])
}

fn pat_str_lits(pat: &Pat) -> Option<Vec<String>> {
    match pat {
        Pat::Or(o) => {
            let mut out = Vec::new();
            for c in &o.cases {
                out.extend(pat_str_lits(c)?);
            }
            Some(out)
        }
        Pat::TupleStruct(t) => {
            let last = t.path.segments.last()?.ident.to_string();
            if last != "Some" && last != "Single" {
                return None;
            }
            pat_str_lits(t.elems.first()?)
        }
        Pat::Lit(l) => match &l.lit {
            Lit::Str(s) => Some(vec![s.value()]),
            _ => None,
        },
        _ => None,
    }
}

/// `fact_of`, where a name may be a parameter with a known value.
fn fact_with(expr: &Expr, vals: &BTreeMap<String, Fact>) -> Fact {
    let peeled = peel(expr);
    if let Expr::Path(p) = peeled {
        if let Some(fact) = p.path.get_ident().and_then(|id| vals.get(&id.to_string())) {
            return fact.clone();
        }
    }
    if let Expr::Call(c) = peeled {
        if matches!(path_last(&c.func).as_deref(), Some("Some" | "Single" | "Multiple")) && !vals.is_empty() {
            return there(c.args.first().map(|a| fact_with(a, vals)).unwrap_or(Fact::Unknown));
        }
    }
    fact_of(expr)
}

fn fact_of(expr: &Expr) -> Fact {
    let expr = peel(expr);
    match expr {
        Expr::Lit(ExprLit {
            lit: Lit::Str(s), ..
        }) => Fact::Lit(s.value()),
        Expr::Path(p) if p.path.is_ident("None") => Fact::Absent,
        Expr::Call(c)
            if matches!(
                path_last(&c.func).as_deref(),
                Some("Some") | Some("Single") | Some("Multiple")
            ) =>
        {
            there(c.args.first().map(fact_of).unwrap_or(Fact::Unknown))
        }
        Expr::Call(c) if is_string_new(&c.func) && c.args.is_empty() => Fact::Lit(String::new()),
        Expr::Macro(m) if m.mac.path.is_ident("format") => fact_of_format(&m.mac),
        Expr::Macro(m) if m.mac.path.is_ident("vec") => fact_of_vec_mac(&m.mac),
        Expr::Array(a) => Fact::Array(a.elems.iter().map(fact_of).collect()),
        Expr::Struct(s) => fact_of_struct(s),
        // Not read. It may be `None` as well as any value, so it gets no label:
        // `Unknown` would say it is there.
        _ => Fact::Unobserved,
    }
}

fn fact_of_struct(s: &syn::ExprStruct) -> Fact {
    let mut m = std::collections::BTreeMap::new();
    for f in &s.fields {
        let syn::Member::Named(id) = &f.member else {
            continue;
        };
        m.insert(id.to_string(), fact_of(&f.expr));
    }
    Fact::Record(m)
}

fn fact_of_vec_mac(mac: &syn::Macro) -> Fact {
    let parser = Punctuated::<Expr, Token![,]>::parse_terminated;
    let Ok(args) = parser.parse2(mac.tokens.clone()) else {
        return Fact::Array(vec![]);
    };
    Fact::Array(args.iter().map(fact_of).collect())
}

fn is_string_new(func: &Expr) -> bool {
    let Expr::Path(p) = peel(func) else {
        return false;
    };
    let segs: Vec<_> = p
        .path
        .segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect();
    segs.windows(2).any(|w| w[0] == "String" && w[1] == "new")
}

fn fact_of_format(mac: &syn::Macro) -> Fact {
    let parser = Punctuated::<Expr, Token![,]>::parse_terminated;
    let Ok(args) = parser.parse2(mac.tokens.clone()) else {
        return Fact::Unknown;
    };
    let mut args = args.into_iter();
    let Some(fmt) = args.next().as_ref().and_then(lit_str) else {
        return Fact::Unknown;
    };
    let mut lits = Vec::new();
    for a in args {
        match fact_of(&a) {
            Fact::Lit(s) => lits.push(s),
            _ => return Fact::Unknown,
        }
    }
    match fill_braces(&fmt, &lits) {
        Some(s) => Fact::Lit(s),
        None => Fact::Unknown,
    }
}

fn fill_braces(fmt: &str, args: &[String]) -> Option<String> {
    let mut out = String::new();
    let mut chars = fmt.chars().peekable();
    let mut i = 0;
    while let Some(c) = chars.next() {
        if c == '{' {
            match chars.peek() {
                Some('{') => {
                    chars.next();
                    out.push('{');
                }
                Some('}') => {
                    chars.next();
                    out.push_str(args.get(i)?);
                    i += 1;
                }
                _ => return None,
            }
        } else if c == '}' {
            if chars.peek() == Some(&'}') {
                chars.next();
                out.push('}');
            } else {
                return None;
            }
        } else {
            out.push(c);
        }
    }
    (i == args.len()).then_some(out)
}

fn path_last(expr: &Expr) -> Option<String> {
    match peel(expr) {
        Expr::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
        _ => None,
    }
}

fn called_name(expr: &Expr) -> Option<String> {
    match peel(expr) {
        Expr::Call(c) => path_last(&c.func),
        Expr::MethodCall(m) => Some(m.method.to_string()),
        _ => None,
    }
}

fn call_touches_subject(expr: &Expr, subject: &str) -> bool {
    match peel(expr) {
        Expr::Call(c) => c.args.iter().any(|a| is_subject(a, subject)),
        Expr::MethodCall(m) => is_subject(&m.receiver, subject),
        _ => false,
    }
}

fn is_default(expr: &Expr) -> bool {
    let Expr::Call(c) = peel(expr) else {
        return false;
    };
    let Expr::Path(p) = peel(&c.func) else {
        return false;
    };
    p.path.segments.last().is_some_and(|s| s.ident == "default")
}
