//! Evaluate Invariants of a Schema against one observed state (`ValueCtx`).

use crate::absval::{Atom, Others, Partial, Slot};
use crate::ir::{Field, Form, Invariant, Locator, Predicate, Rewrite, Schema, ValueCtx};
use crate::observe::Fact;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindingKind {
    Fail,
    Undecidable,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub kind: FindingKind,
    pub schema: String,
    pub field: String,
    pub message: String,
    pub site: Option<String>,
}

/// A site muted by `#[except("…")]`. Not a Fail. Follow into that fn still runs.
#[derive(Debug, Clone)]
pub struct Skip {
    pub site: String,
    pub reason: String,
}

#[derive(Debug, Default, Clone)]
pub struct CheckReport {
    pub findings: Vec<Finding>,
    pub skipped: Vec<Skip>,
}

impl CheckReport {
    pub fn fails(&self) -> impl Iterator<Item = &Finding> {
        self.findings.iter().filter(|f| f.kind == FindingKind::Fail)
    }

    pub fn ok(&self) -> bool {
        self.fails().next().is_none()
    }

    pub fn fail_summary(&self) -> String {
        self.fails()
            .map(|f| match &f.site {
                Some(site) => format!("  {} @ {site}: {}", f.field, f.message),
                None => format!("  {}: {}", f.field, f.message),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Every finding the walk could not decide, one per line.
    pub fn undecided_summary(&self) -> String {
        self.findings
            .iter()
            .filter(|f| f.kind == FindingKind::Undecidable)
            .map(|f| match &f.site {
                Some(site) => format!("  {} @ {site}: {}", f.field, f.message),
                None => format!("  {}: {}", f.field, f.message),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn merge(&mut self, other: CheckReport) {
        self.findings.extend(other.findings);
        self.skipped.extend(other.skipped);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EvalError {
    #[error("{0}")]
    Fail(String),
    #[error("undecidable: {0}")]
    Undecidable(String),
}

/// Eval every field invariant of `schema` against one `ValueCtx`.
pub fn eval_schema(schema: &Schema, ctx: &ValueCtx, site_label: Option<&str>) -> CheckReport {
    let mut report = CheckReport::default();
    for field in &schema.fields {
        for prop in &field.invariants {
            if let Some(inner) = optional_nested(prop) {
                match ctx.read(&field.name) {
                    Slot::Absent => {}
                    _ => report.merge(eval_walk(ctx, &field.name, inner, site_label)),
                }
            } else if let Invariant::Nested(inner) = prop {
                report.merge(eval_walk(ctx, &field.name, inner, site_label));
            } else {
                push_eval(
                    &mut report,
                    schema,
                    &field.name,
                    site_label,
                    eval_invariant(ctx, field, prop),
                );
            }
        }
        if let Some(w) = &field.wire {
            if let Some(pos) = w.pos {
                push_eval(
                    &mut report,
                    schema,
                    &field.name,
                    site_label,
                    eval_invariant(ctx, field, &Invariant::At(pos)),
                );
            }
            if let Some(len) = w.len {
                push_eval(
                    &mut report,
                    schema,
                    &field.name,
                    site_label,
                    eval_invariant(ctx, field, &Invariant::Width(len)),
                );
            }
        }
    }
    push_eval(
        &mut report,
        schema,
        "*",
        site_label,
        eval_tiling(schema, ctx),
    );
    if let Some(rules) = &schema.rest {
        // Every name the Schema does not list is scored by `rest`. One that is
        // seen and illegal is illegal whatever else there is.
        let listed = |name: &String| schema.fields.iter().any(|f| f.name == *name);
        for (name, slot) in &ctx.root.fields {
            if listed(name) || slot.is_unseen_empty() {
                continue;
            }
            let field_slot = Field {
                name: name.clone(),
                locator: Locator::Path(name.clone()),
                invariants: vec![],
                wire: None,
            };
            for rule in rules {
                push_eval(
                    &mut report,
                    schema,
                    name,
                    site_label,
                    eval_invariant(ctx, &field_slot, rule),
                );
            }
        }
        // A photo that was not seen whole may hide names. None seen is then
        // not "there are none": it is not a pass.
        if !ctx.is_whole() {
            push_eval(
                &mut report,
                schema,
                "*",
                site_label,
                Err(EvalError::Undecidable(format!(
                    "rest: `{}` was not observed whole; names not seen may exist",
                    schema.name
                ))),
            );
        }
    }
    report
}

/// `when(P, rewrite I)`: P on `pre`, I on `write` as `rw.field`.
pub fn eval_rewrite(
    schema: &Schema,
    rw: &Rewrite,
    pre: &ValueCtx,
    write: &Fact,
    site_label: Option<&str>,
) -> CheckReport {
    let mut report = CheckReport::default();
    // The write is one fact, scored once, where P holds on `pre`.
    let (holds, undecided) = match eval_predicate(pre, &rw.pred) {
        Ok(h) => (h, None),
        Err(e) => (false, Some(e)),
    };
    if holds {
        let ctx = ValueCtx::default().put(&rw.field, write.clone());
        let field = Field {
            name: rw.field.clone(),
            locator: Locator::Path(rw.field.clone()),
            invariants: vec![],
            wire: None,
        };
        push_eval(
            &mut report,
            schema,
            &rw.field,
            site_label,
            eval_invariant(&ctx, &field, &rw.then),
        );
    } else if let Some(e) = undecided {
        push_eval(&mut report, schema, &rw.field, site_label, Err(e));
    }
    report
}

pub fn eval_rewrites(
    schema: &Schema,
    pre: &ValueCtx,
    field: &str,
    write: &Fact,
    site_label: Option<&str>,
) -> CheckReport {
    let mut report = CheckReport::default();
    for rw in &schema.rewrites {
        if rw.field == field {
            report.merge(eval_rewrite(schema, rw, pre, write, site_label));
        }
    }
    report
}

pub fn eval_invariant(ctx: &ValueCtx, field: &Field, prop: &Invariant) -> Result<(), EvalError> {
    // All readers resolve alike — the scored slot too. A dotted name with no
    // flat key reaches through records, and what it finds is seated flat for
    // the rule (and the path split below) to read. Unobserved stays unseated:
    // every rule says so honestly on its own.
    let seated;
    let ctx = if !ctx.root.fields.contains_key(&field.name) && field.name.contains('.') {
        let resolved = resolve_path(ctx, &field.name);
        if resolved.is_unseen_empty() {
            ctx
        } else {
            let mut through = ctx.clone();
            through.root.fields.insert(field.name.clone(), resolved);
            seated = through;
            &seated
        }
    } else {
        ctx
    };
    match prop {
        Invariant::Defined => match ctx.read(&field.name) {
            Slot::Unseen(_) => Err(EvalError::Undecidable(format!(
                "Invariant defined: `{0}` unobserved",
                field.name
            ))),
            Slot::Absent => Err(EvalError::Fail(format!(
                "Invariant defined failed: field `{}` is absent",
                field.name
            ))),
            Slot::Present(Partial::Unseen(_)) => Err(EvalError::Undecidable(format!(
                "Invariant defined: `{}` unseen",
                field.name
            ))),
            Slot::Present(_) => Ok(()),
        },
        Invariant::Absent => match ctx.read(&field.name) {
            Slot::Unseen(_) => Err(EvalError::Undecidable(format!(
                "Invariant absent: `{}` unobserved",
                field.name
            ))),
            Slot::Absent => Ok(()),
            Slot::Present(_) => Err(EvalError::Fail(format!(
                "Invariant absent failed: field `{}` is present",
                field.name
            ))),
        },
        Invariant::OneOf(allowed) => eval_one_of(ctx, &field.name, allowed),
        Invariant::Refine(r) => eval_refine(ctx, &field.name, r),
        Invariant::Nested(inner) => eval_walk_result(ctx, &field.name, inner),
        Invariant::Each { from, rule } => eval_items(ctx, field, "each", |items| {
            all_of((*from..items.len()).map(|i| eval_place(ctx, field, items, i, rule)))
        }),
        Invariant::Item(at, rule) => {
            eval_items(ctx, field, "item", |items| eval_place(ctx, field, items, *at, rule))
        }
        Invariant::CmpField(op, other) => eval_cmp_field(ctx, &field.name, *op, other),
        Invariant::Unique => eval_unique(ctx, &field.name),
        Invariant::Shape(form) => eval_shape(ctx, &field.name, *form),
        Invariant::At(expected) => {
            let got = ctx
                .wire
                .get(&field.name)
                .and_then(|w| w.pos)
                .ok_or_else(|| {
                    EvalError::Undecidable(format!(
                        "Invariant at({expected}): no observed pos for `{}`",
                        field.name
                    ))
                })?;
            if got == *expected {
                Ok(())
            } else {
                Err(EvalError::Fail(format!(
                    "Invariant at({expected}) failed: observed pos {got} for `{}`",
                    field.name
                )))
            }
        }
        Invariant::Width(expected) => {
            let got = ctx
                .wire
                .get(&field.name)
                .and_then(|w| w.len)
                .ok_or_else(|| {
                    EvalError::Undecidable(format!(
                        "Invariant width({expected}): no observed len for `{}`",
                        field.name
                    ))
                })?;
            if got == *expected {
                Ok(())
            } else {
                Err(EvalError::Fail(format!(
                    "Invariant width({expected}) failed: observed len {got} for `{}`",
                    field.name
                )))
            }
        }
        Invariant::When { pred, then } => match eval_predicate(ctx, pred)? {
            true => eval_invariant(ctx, field, then),
            false => Ok(()),
        },
        Invariant::All(props) => all_of(props.iter().map(|p| eval_invariant(ctx, field, p))),
        Invariant::One(options) => {
            let mut fits = 0;
            let mut undecidable = None;
            let mut why = Vec::new();
            for option in options {
                match eval_invariant(ctx, field, option) {
                    Ok(()) => fits += 1,
                    Err(e @ EvalError::Undecidable(_)) => undecidable = Some(e),
                    Err(EvalError::Fail(m)) => why.push(m),
                }
            }
            let n = options.len();
            // Two fit: too many already, whatever an undecided option would say.
            if fits >= 2 {
                return Err(EvalError::Fail(format!(
                    "Invariant one failed: `{}` fits {fits} of {n} options, and exactly one must",
                    field.name
                )));
            }
            // An undecided option might be the second that fits, or the only one.
            if let Some(e) = undecidable {
                return Err(e);
            }
            match fits {
                1 => Ok(()),
                _ => Err(EvalError::Fail(format!(
                    "Invariant one failed: `{}` fits none of {n} options: {}",
                    field.name,
                    numbered(&why)
                ))),
            }
        }
        Invariant::Use(rule) => eval_use(ctx, field, rule),
        Invariant::Any(props) => {
            let mut why = Vec::new();
            let mut undecidable = None;
            for p in props {
                match eval_invariant(ctx, field, p) {
                    Ok(()) => return Ok(()),
                    Err(e @ EvalError::Undecidable(_)) => undecidable = Some(e),
                    Err(EvalError::Fail(m)) => why.push((p, m)),
                }
            }
            // `or_absent` = Any(I, Absent). Present + Unknown: I is Undecidable,
            // Absent is Fail — keep Undecidable, not “absent failed”.
            if let Some(e) = undecidable {
                return Err(e);
            }
            // Nothing fits. Say why for each option — but "or not there" is
            // not worth saying of a value that is there.
            if why.len() > 1 {
                why.retain(|(option, _)| !matches!(option, Invariant::Absent));
            }
            Err(EvalError::Fail(match why.len() {
                0 => "Invariant any: empty".into(),
                1 => why.remove(0).1,
                n => {
                    let reasons: Vec<String> = why.into_iter().map(|(_, m)| m).collect();
                    format!(
                        "Invariant any failed: `{}` fits none of {n} options: {}",
                        field.name,
                        numbered(&reasons)
                    )
                }
            }))
        }
    }
}

/// `(1) …; (2) …` — why each option did not fit.
fn numbered(reasons: &[String]) -> String {
    reasons
        .iter()
        .enumerate()
        .map(|(i, m)| format!("({}) {m}", i + 1))
        .collect::<Vec<_>>()
        .join("; ")
}

/// How deep a named rule may unfold into itself. A rule that goes one level
/// into the value each time ends when the value does; this is for the rule
/// that never reaches the value at all.
const USE_DEPTH: usize = 64;

thread_local! {
    static USING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn eval_use(ctx: &ValueCtx, field: &Field, rule: &crate::ir::Rule) -> Result<(), EvalError> {
    let Some(body) = rule.body() else {
        return Err(EvalError::Undecidable(format!(
            "rule `{}` has no body to score with",
            rule.name()
        )));
    };
    let depth = USING.with(|d| d.get());
    if depth >= USE_DEPTH {
        return Err(EvalError::Undecidable(format!(
            "rule `{}` is still unfolding {USE_DEPTH} deep; it may never reach the value",
            rule.name()
        )));
    }
    USING.with(|d| d.set(depth + 1));
    let answer = eval_invariant(ctx, field, body);
    USING.with(|d| d.set(depth));
    answer
}

/// The items of the list at `field`, for a rule about a list (`each`, `item`).
/// Anything that is Known not to be a list fails the rule; what is not known
/// leaves it undecided.
fn eval_items(
    ctx: &ValueCtx,
    field: &Field,
    rule: &str,
    score: impl FnOnce(&[Slot]) -> Result<(), EvalError>,
) -> Result<(), EvalError> {
    let name = &field.name;
    match ctx.read(name) {
        Slot::Unseen(_) | Slot::Present(Partial::Unseen(_)) => Err(EvalError::Undecidable(format!(
            "Invariant {rule}: `{name}` unseen"
        ))),
        Slot::Absent => Err(EvalError::Fail(format!(
            "Invariant {rule} failed: `{name}` is absent"
        ))),
        Slot::Present(Partial::List(items)) => score(items),
        Slot::Present(_) => Err(EvalError::Fail(format!(
            "Invariant {rule} failed: `{name}` is not a list"
        ))),
    }
}

/// One place of a list, scored as its own slot: named by its place, with the
/// fields beside the list still in view. A place past the end is Absent.
fn eval_place(
    ctx: &ValueCtx,
    field: &Field,
    items: &[Slot],
    at: usize,
    rule: &Invariant,
) -> Result<(), EvalError> {
    let slot = Field {
        name: format!("{}[{at}]", field.name),
        locator: field.locator.clone(),
        invariants: vec![],
        wire: None,
    };
    let mut here = ctx.clone();
    here.root.fields.insert(
        slot.name.clone(),
        items.get(at).cloned().unwrap_or(Slot::Absent),
    );
    eval_invariant(&here, &slot, rule)
}

/// Resolve a dotted path: the longest flat key that matches, then down
/// through objects. An `Others::Absent` object without the member surely lacks
/// it; an `Others::Unseen` object without it was not looked at; a scalar or a
/// list surely has no named member at all.
fn resolve_path(ctx: &ValueCtx, path: &str) -> Slot {
    let segs: Vec<&str> = path.split('.').collect();
    for cut in (1..=segs.len()).rev() {
        let key = segs[..cut].join(".");
        if !ctx.root.fields.contains_key(&key) {
            continue;
        }
        let mut cur = ctx.root.fields[&key].clone();
        for seg in &segs[cut..] {
            cur = match cur {
                Slot::Present(Partial::Object(obj)) => obj.read(seg).clone(),
                Slot::Unseen(_) | Slot::Present(Partial::Unseen(_)) => return Slot::unseen(),
                // a scalar, a list, or nothing: surely no member of this name
                Slot::Absent | Slot::Present(Partial::Scalar(_) | Partial::List(_)) => {
                    return Slot::Absent
                }
            };
        }
        return cur;
    }
    match ctx.root.others {
        Others::Absent => Slot::Absent,
        Others::Unseen => Slot::unseen(),
    }
}

/// This slot compared to the photo's value at `other`.
fn eval_cmp_field(
    ctx: &ValueCtx,
    name: &str,
    op: crate::ir::CmpOp,
    other: &str,
) -> Result<(), EvalError> {
    let left = resolve_path(ctx, name);
    let right = resolve_path(ctx, other);
    if matches!(left, Slot::Unseen(_)) {
        return Err(EvalError::Undecidable(format!(
            "Invariant eq_field: `{name}` unobserved"
        )));
    }
    if matches!(right, Slot::Unseen(_)) {
        return Err(EvalError::Undecidable(format!(
            "Invariant eq_field: `{other}` unobserved"
        )));
    }
    match op {
        crate::ir::CmpOp::Eq => eq_pair(name, other, &left, &right),
        op => ordered_pair(name, other, op, &left, &right),
    }
}

/// Order is a fact about numbers. A hole is a hole; everything else that is
/// not a number — a string, a boolean, nothing at all — has no place in an
/// order, and that is Known.
fn ordered_pair(
    name: &str,
    other: &str,
    op: crate::ir::CmpOp,
    l: &Slot,
    r: &Slot,
) -> Result<(), EvalError> {
    use crate::ir::CmpOp;
    if matches!(l, Slot::Unseen(_) | Slot::Present(Partial::Unseen(_)))
        || matches!(r, Slot::Unseen(_) | Slot::Present(Partial::Unseen(_)))
    {
        return Err(EvalError::Undecidable(format!(
            "Invariant cmp_field on `{name}`: a side is unseen"
        )));
    }
    let number = |v: &Slot, at: &str| match v {
        Slot::Present(Partial::Scalar(Atom::Num(n))) => Ok(*n),
        Slot::Absent => Err(EvalError::Fail(format!(
            "Invariant cmp_field failed: `{at}` is absent, which has no place in an order"
        ))),
        other_val => Err(EvalError::Fail(format!(
            "Invariant cmp_field failed: `{at}` = {other_val:?}, not a number"
        ))),
    };
    let (a, b) = (number(l, name)?, number(r, other)?);
    let (holds, sign) = match op {
        CmpOp::Le => (a <= b, "<="),
        CmpOp::Lt => (a < b, "<"),
        CmpOp::Ge => (a >= b, ">="),
        CmpOp::Gt => (a > b, ">"),
        CmpOp::Eq => unreachable!("Eq takes the equality path"),
    };
    if holds {
        Ok(())
    } else {
        Err(EvalError::Fail(format!(
            "Invariant cmp_field failed: `{name}` = {a}, not {sign} `{other}` = {b}"
        )))
    }
}

fn eq_pair(name: &str, other: &str, l: &Slot, r: &Slot) -> Result<(), EvalError> {
    match (l, r) {
        (Slot::Unseen(_) | Slot::Present(Partial::Unseen(_)), _)
        | (_, Slot::Unseen(_) | Slot::Present(Partial::Unseen(_))) => {
            Err(EvalError::Undecidable(format!(
                "Invariant eq_field on `{name}`: a side is unseen"
            )))
        }
        (Slot::Absent, Slot::Absent) => Ok(()),
        (Slot::Absent, _) | (_, Slot::Absent) => Err(EvalError::Fail(format!(
            "Invariant eq_field failed: one of `{name}` and `{other}` is absent"
        ))),
        _ => {
            let read = |v: &Slot, at: &str| {
                crate::absval::Value::of(v).map_err(|why| {
                    EvalError::Undecidable(format!("Invariant eq_field on `{at}`: {why}"))
                })
            };
            let (lv, rv) = (read(l, name)?, read(r, other)?);
            if lv == rv {
                Ok(())
            } else {
                Err(EvalError::Fail(format!(
                    "Invariant eq_field failed: `{name}` = {lv:?}, but `{other}` = {rv:?}"
                )))
            }
        }
    }
}

/// Every one of these must hold. The answers combine by one law, and it does
/// not read their order: a Fail is a Fail wherever it stands; failing that, one
/// Undecidable leaves the whole Undecidable; only all-Pass is Pass.
fn all_of(answers: impl IntoIterator<Item = Result<(), EvalError>>) -> Result<(), EvalError> {
    let mut undecided = None;
    for answer in answers {
        match answer {
            Ok(()) => {}
            Err(fail @ EvalError::Fail(_)) => return Err(fail),
            Err(e) => {
                undecided.get_or_insert(e);
            }
        }
    }
    undecided.map_or(Ok(()), Err)
}

fn eval_shape(ctx: &ValueCtx, field: &str, form: Form) -> Result<(), EvalError> {
    match (form, ctx.read(field)) {
        (_, Slot::Unseen(_) | Slot::Present(Partial::Unseen(_))) => Err(EvalError::Undecidable(
            format!("Invariant shape: `{field}` unseen"),
        )),
        (_, Slot::Absent) => Err(EvalError::Fail(format!(
            "Invariant shape failed: `{field}` is absent"
        ))),
        (Form::Scalar, Slot::Present(Partial::Scalar(_))) => Ok(()),
        (Form::Array, Slot::Present(Partial::List(_))) => Ok(()),
        (Form::Record, Slot::Present(Partial::Object(_))) => Ok(()),
        (Form::Scalar, _) => Err(EvalError::Fail(format!(
            "Invariant shape failed: `{field}` is not scalar"
        ))),
        (Form::Array, _) => Err(EvalError::Fail(format!(
            "Invariant shape failed: `{field}` is not array"
        ))),
        (Form::Record, _) => Err(EvalError::Fail(format!(
            "Invariant shape failed: `{field}` is not a record"
        ))),
    }
}

fn eval_refine(
    ctx: &ValueCtx,
    field: &str,
    r: &crate::ir::RefineFn,
) -> Result<(), EvalError> {
    r.run(ctx.read(field)).map_err(|e| match e {
        crate::absval::ApplyErr::Fail(m) => {
            EvalError::Fail(format!("Invariant refine failed: `{field}` {m}"))
        }
        crate::absval::ApplyErr::Undecidable(m) => {
            EvalError::Undecidable(format!("Invariant refine on `{field}`: {m}"))
        }
    })
}

fn eval_one_of(ctx: &ValueCtx, field: &str, allowed: &[String]) -> Result<(), EvalError> {
    eval_one_of_slot(field, allowed, ctx.read(field))
}

fn eval_one_of_slot(field: &str, allowed: &[String], slot: &Slot) -> Result<(), EvalError> {
    match slot {
        Slot::Absent => Err(EvalError::Fail(format!(
            "Invariant oneOf failed: `{field}` is absent (not in {allowed:?})"
        ))),
        Slot::Unseen(_) | Slot::Present(Partial::Unseen(_)) => Err(EvalError::Undecidable(
            format!("Invariant oneOf on `{field}`: value unseen"),
        )),
        Slot::Present(Partial::Object(_)) => Err(EvalError::Fail(format!(
            "Invariant oneOf failed: `{field}` is a record"
        ))),
        Slot::Present(Partial::List(xs)) => {
            let mut und = None;
            for x in xs {
                match eval_one_of_slot(field, allowed, x) {
                    Ok(()) => {}
                    Err(EvalError::Fail(m)) => return Err(EvalError::Fail(m)),
                    Err(e) => und = Some(e),
                }
            }
            match und {
                Some(e) => Err(e),
                None => Ok(()),
            }
        }
        // The set is of strings: `5` is not the `"5"` that spells it.
        Slot::Present(Partial::Scalar(s)) => {
            if allowed.iter().any(|a| s.is_str(a)) {
                Ok(())
            } else {
                Err(EvalError::Fail(format!(
                    "Invariant oneOf failed: `{field}` = {s:?} not in {allowed:?}"
                )))
            }
        }
    }
}

fn eval_unique(ctx: &ValueCtx, field: &str) -> Result<(), EvalError> {
    match ctx.read(field) {
        Slot::Unseen(_) | Slot::Present(Partial::Unseen(_)) => Err(EvalError::Undecidable(
            format!("Invariant unique: `{field}` unseen"),
        )),
        Slot::Absent => Err(EvalError::Fail(format!(
            "Invariant unique failed: `{field}` is absent"
        ))),
        Slot::Present(Partial::Scalar(_) | Partial::Object(_)) => Ok(()),
        Slot::Present(Partial::List(xs)) => {
            // Pass is a claim about every item. An item this rule cannot
            // compare (Unseen, an object, a list, an Absent) is not skipped:
            // it leaves the list Undecidable. A Known duplicate is a Fail
            // wherever it stands.
            let mut seen: Vec<&Atom> = Vec::new();
            let mut und: Option<&'static str> = None;
            for x in xs {
                match x {
                    Slot::Present(Partial::Scalar(s)) => {
                        if seen.contains(&s) {
                            return Err(EvalError::Fail(format!(
                                "Invariant unique failed: `{field}` duplicates {s:?}"
                            )));
                        }
                        seen.push(s);
                    }
                    Slot::Unseen(_) | Slot::Present(Partial::Unseen(_)) => {
                        und = und.or(Some("element unseen"))
                    }
                    Slot::Present(Partial::Object(_)) => {
                        und = und.or(Some("a record item is not compared"))
                    }
                    Slot::Present(Partial::List(_)) => {
                        und = und.or(Some("a list item is not compared"))
                    }
                    Slot::Absent => und = und.or(Some("an absent item is not compared")),
                }
            }
            match und {
                Some(why) => Err(EvalError::Undecidable(format!(
                    "Invariant unique on `{field}`: {why}"
                ))),
                None => Ok(()),
            }
        }
    }
}

fn pred_scalar(
    field: &str,
    what: &str,
    slot: &Slot,
    atom_fits: impl Fn(&Atom) -> bool,
    except_fits: impl Fn(&std::collections::BTreeSet<String>) -> Option<bool>,
) -> Result<bool, EvalError> {
    match slot {
        Slot::Absent => Ok(false),
        Slot::Unseen(ex) | Slot::Present(Partial::Unseen(ex)) => match except_fits(ex) {
            Some(b) => Ok(b),
            None => Err(EvalError::Undecidable(format!(
                "Predicate {field}{what}: unseen"
            ))),
        },
        Slot::Present(Partial::List(_) | Partial::Object(_)) => Err(EvalError::Undecidable(
            format!("Predicate {field}{what}: not a known scalar"),
        )),
        Slot::Present(Partial::Scalar(s)) => Ok(atom_fits(s)),
    }
}

fn eval_predicate(ctx: &ValueCtx, pred: &Predicate) -> Result<bool, EvalError> {
    match pred {
        Predicate::Eq { field, lit } => pred_scalar(
            field,
            &format!("=={lit:?}"),
            &resolve_path(ctx, field),
            |s| s.is_str(lit),
            |ex| ex.contains(lit).then_some(false),
        ),
        Predicate::In { field, lits } => pred_scalar(
            field,
            &format!(" in {lits:?}"),
            &resolve_path(ctx, field),
            |s| lits.iter().any(|l| s.is_str(l)),
            |ex| lits.iter().all(|l| ex.contains(l)).then_some(false),
        ),
        Predicate::Defined { field } => match resolve_path(ctx, field) {
            Slot::Unseen(_) => Err(EvalError::Undecidable(format!(
                "Predicate {field} defined: unobserved"
            ))),
            Slot::Absent => Ok(false),
            Slot::Present(_) => Ok(true),
        },
        // Three-valued, and blind to order: one `false` settles an `and`, one
        // `true` settles an `or`, on whichever side the unread part stands.
        Predicate::And(xs) => settled_by(ctx, xs, false),
        Predicate::Or(xs) => settled_by(ctx, xs, true),
        Predicate::Not(x) => Ok(!eval_predicate(ctx, x)?),
    }
}

fn optional_nested(prop: &Invariant) -> Option<&Schema> {
    let Invariant::Any(xs) = prop else {
        return None;
    };
    let mut inner = None;
    let mut absent = false;
    for x in xs {
        match x {
            Invariant::Nested(s) => inner = Some(s.as_ref()),
            Invariant::Absent => absent = true,
            _ => return None,
        }
    }
    if absent {
        inner
    } else {
        None
    }
}

fn eval_walk(
    ctx: &ValueCtx,
    field: &str,
    inner: &Schema,
    site: Option<&str>,
) -> CheckReport {
    // The walked slot resolves like every other reader.
    let resolved = if ctx.root.fields.contains_key(field) {
        ctx.read(field).clone()
    } else {
        resolve_path(ctx, field)
    };
    eval_walk_val(field, &resolved, inner, site)
}

fn eval_walk_val(
    path: &str,
    slot: &Slot,
    inner: &Schema,
    site: Option<&str>,
) -> CheckReport {
    match slot {
        Slot::Unseen(_) => {
            let mut r = CheckReport::default();
            push_eval(
                &mut r,
                inner,
                path,
                site,
                Err(EvalError::Undecidable(format!(
                    "nested `{}`: `{path}` unobserved",
                    inner.name
                ))),
            );
            r
        }
        Slot::Absent => {
            let mut r = CheckReport::default();
            push_eval(
                &mut r,
                inner,
                path,
                site,
                Err(EvalError::Fail(format!(
                    "nested `{}` failed: `{path}` is absent",
                    inner.name
                ))),
            );
            r
        }
        Slot::Present(Partial::Unseen(_)) => {
            let mut r = CheckReport::default();
            push_eval(
                &mut r,
                inner,
                path,
                site,
                Err(EvalError::Undecidable(format!(
                    "nested `{}` on `{path}`: unseen",
                    inner.name
                ))),
            );
            r
        }
        Slot::Present(Partial::Object(obj)) => {
            let sub = ValueCtx {
                root: obj.clone(),
                wire: Default::default(),
            };
            prefix_report(path, eval_schema(inner, &sub, site))
        }
        Slot::Present(Partial::List(xs)) => {
            let mut out = CheckReport::default();
            for (i, x) in xs.iter().enumerate() {
                out.merge(eval_walk_val(&format!("{path}[{i}]"), x, inner, site));
            }
            out
        }
        Slot::Present(Partial::Scalar(_)) => {
            let mut r = CheckReport::default();
            push_eval(
                &mut r,
                inner,
                path,
                site,
                Err(EvalError::Fail(format!(
                    "nested `{}` failed: `{path}` is not a record",
                    inner.name
                ))),
            );
            r
        }
    }
}

fn prefix_report(parent: &str, mut report: CheckReport) -> CheckReport {
    for f in &mut report.findings {
        f.field = format!("{parent}.{}", f.field);
    }
    report
}

fn eval_walk_result(ctx: &ValueCtx, field: &str, inner: &Schema) -> Result<(), EvalError> {
    let r = eval_walk(ctx, field, inner, None);
    if let Some(f) = r.fails().next() {
        return Err(EvalError::Fail(f.message.clone()));
    }
    if let Some(f) = r
        .findings
        .iter()
        .find(|f| f.kind == FindingKind::Undecidable)
    {
        return Err(EvalError::Undecidable(f.message.clone()));
    }
    Ok(())
}

/// `and` is settled by one `false`; `or` by one `true`. If no part settles it,
/// a part that could not be read leaves it unread.
fn settled_by(ctx: &ValueCtx, parts: &[Predicate], settles: bool) -> Result<bool, EvalError> {
    let mut unread = None;
    for part in parts {
        match eval_predicate(ctx, part) {
            Ok(answer) if answer == settles => return Ok(settles),
            Ok(_) => {}
            Err(e) => {
                unread.get_or_insert(e);
            }
        }
    }
    unread.map_or(Ok(!settles), Err)
}

/// Painted spans must sit on the tape and not overlap. Holes are padding.
fn eval_tiling(schema: &Schema, ctx: &ValueCtx) -> Result<(), EvalError> {
    let Some(n) = schema.width else {
        return Ok(());
    };
    let spans: Vec<(&str, usize, usize)> = schema
        .fields
        .iter()
        .filter_map(|f| {
            let w = ctx.wire.get(&f.name)?;
            Some((f.name.as_str(), w.pos?, w.len?))
        })
        .collect();
    if spans.is_empty() {
        return Ok(());
    }

    let mut cover: Vec<Option<&str>> = vec![None; n];
    for (name, pos, len) in &spans {
        if *pos == 0 {
            return Err(EvalError::Fail(format!(
                "tiling: `{name}` pos is 0 (positions are 1-based)"
            )));
        }
        let start = pos - 1;
        if start.saturating_add(*len) > n {
            return Err(EvalError::Fail(format!(
                "tiling: `{name}` [{pos}..{end}) past width {n}",
                end = pos + len
            )));
        }
        for (offset, slot) in cover[start..start + *len].iter_mut().enumerate() {
            if let Some(other) = *slot {
                return Err(EvalError::Fail(format!(
                    "tiling: `{name}` overlaps `{other}` at pos {}",
                    start + offset + 1
                )));
            }
            *slot = Some(*name);
        }
    }
    Ok(())
}

fn push_eval(
    report: &mut CheckReport,
    schema: &Schema,
    field: &str,
    site_label: Option<&str>,
    result: Result<(), EvalError>,
) {
    match result {
        Ok(()) => {}
        Err(EvalError::Fail(message)) => report.findings.push(Finding {
            kind: FindingKind::Fail,
            schema: schema.name.clone(),
            field: field.to_string(),
            message,
            site: site_label.map(str::to_string),
        }),
        Err(EvalError::Undecidable(message)) => report.findings.push(Finding {
            kind: FindingKind::Undecidable,
            schema: schema.name.clone(),
            field: field.to_string(),
            message,
            site: site_label.map(str::to_string),
        }),
    }
}
