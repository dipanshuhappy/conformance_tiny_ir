//! Native Node binding. A host is one more **frontend + Observe backend**; the
//! kernel is unchanged.
//!
//! The one hard constraint is `RefineFn: Send + Sync + 'static`, which a JS
//! function handle can never satisfy. So the Schema never holds a JS value —
//! it holds a `u32`. The handles live in a thread-local that is installed for
//! the duration of one synchronous `eval` and removed on the way out. That is
//! what buys `Send + Sync` honestly, with no `unsafe` anywhere in this crate.

#[macro_use]
extern crate napi_derive;

use std::cell::RefCell;
use std::collections::btree_map::Entry;
use std::collections::BTreeMap;

use conformance_lang::{
    eval_schema, fail, pass, refine_score, refine_score_on, undecidable, AbsVal, Atom,
    FindingKind, Refines, Schema, SchemaData, Score, Value as Known, ValueCtx,
};
use napi::{Env, JsFunction, JsObject, JsUnknown, Result, ValueType};
use serde_json::{Map, Value};

fn reason(msg: impl Into<String>) -> napi::Error {
    napi::Error::from_reason(msg.into())
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

struct Host {
    env: Env,
    impls: Vec<JsFunction>,
}

/// Installs one call's table and restores the one it displaced — a stack, so a
/// refine that calls `eval` again gets its own table and hands the outer back.
struct HostGuard(Option<Host>);

impl HostGuard {
    fn install(env: Env, impls: Vec<JsFunction>) -> Self {
        HostGuard(HOST.with(|h| h.replace(Some(Host { env, impls }))))
    }
}

impl Drop for HostGuard {
    fn drop(&mut self) {
        let prev = self.0.take();
        HOST.with(|h| {
            if let Ok(mut h) = h.try_borrow_mut() {
                *h = prev;
            }
        });
    }
}

/// The table, lent out of the cell while JS runs — a move, not a copy — so no
/// borrow is held across the call. Put back on every path.
struct Lent(Option<Host>);

impl Drop for Lent {
    fn drop(&mut self) {
        if let Some(host) = self.0.take() {
            HOST.with(|h| {
                if let Ok(mut h) = h.try_borrow_mut() {
                    *h = Some(host);
                }
            });
        }
    }
}

/// What a host callable is handed: one string (and each string of a list), or
/// the whole Known value at that field. The host says which when it promises
/// the name.
#[derive(Clone, Copy)]
enum Arg<'a> {
    Str(&'a str),
    Whole(&'a Known),
}

impl std::fmt::Debug for Arg<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Arg::Str(s) => write!(f, "{s:?}"),
            Arg::Whole(v) => write!(f, "{v:?}"),
        }
    }
}

fn to_js(env: &Env, value: &Known) -> Result<JsUnknown> {
    Ok(match value {
        Known::Atom(Atom::Str(s)) => env.create_string(s)?.into_unknown(),
        Known::Atom(Atom::Num(n)) => env.create_double(*n)?.into_unknown(),
        Known::Atom(Atom::Bool(b)) => env.get_boolean(*b)?.into_unknown(),
        Known::Atom(Atom::Null) => env.get_null()?.into_unknown(),
        Known::List(xs) => {
            let mut arr = env.create_array_with_length(xs.len())?;
            for (i, x) in xs.iter().enumerate() {
                arr.set_element(i as u32, to_js(env, x)?)?;
            }
            arr.into_unknown()
        }
        Known::Record(m) => {
            let mut obj = env.create_object()?;
            for (k, v) in m {
                obj.set_named_property(k, to_js(env, v)?)?;
            }
            obj.into_unknown()
        }
    })
}

/// `a → Score`, across the boundary. What depends on **this value** is a Score:
/// the host threw or answered a non-boolean for it → Undecidable. Setup errors
/// never reach here — `eval` throws on them before scoring.
fn call_host(id: usize, value: Arg<'_>) -> Score {
    let lent = Lent(HOST.with(|h| h.try_borrow_mut().ok().and_then(|mut h| h.take())));
    let Some(host) = lent.0.as_ref() else {
        return undecidable("host refines are not reachable from this call");
    };
    let Some(f) = host.impls.get(id) else {
        return undecidable(format!("host refine #{id} is out of range"));
    };
    let arg = match value {
        Arg::Str(s) => host.env.create_string(s).map(|s| s.into_unknown()),
        Arg::Whole(v) => to_js(&host.env, v),
    };
    let arg = match arg {
        Ok(a) => a,
        Err(e) => return undecidable(format!("could not pass the value to the host: {e}")),
    };
    let returned = match f.call(None, &[arg]) {
        Ok(v) => v,
        Err(e) => return undecidable(format!("host refine threw: {e}")),
    };
    // The answer is a Score: `true`, `false`, or the same with its reason —
    // `{ fail: "why" }` / `{ undecidable: "why" }`. Nothing else is read as
    // one. A host that answers `undefined` has not said Fail: coercing here is
    // how Unknown silently becomes Fail.
    match returned.get_type() {
        Ok(ValueType::Boolean) => match returned.coerce_to_bool().and_then(|b| b.get_value()) {
            Ok(true) => pass(),
            Ok(false) => fail(format!("= {value:?}")),
            Err(e) => undecidable(format!("host refine answer unreadable: {e}")),
        },
        Ok(ValueType::Object) => match said(returned) {
            Some(Said::Fail(why)) => fail(format!("= {value:?}: {why}")),
            Some(Said::Undecidable(why)) => undecidable(why),
            None => undecidable(
                "host refine answered an object that is not { fail: \"why\" } or { undecidable: \"why\" }",
            ),
        },
        Ok(other) => undecidable(format!("host refine answered {other:?}, not a boolean")),
        Err(e) => undecidable(format!("host refine answer unreadable: {e}")),
    }
}

/// A host's answer with its reason.
enum Said {
    Fail(String),
    Undecidable(String),
}

/// `{ fail: "why" }` or `{ undecidable: "why" }`: exactly one of the two, with
/// a reason that says something. Anything else is not an answer.
fn said(answer: JsUnknown) -> Option<Said> {
    let object = answer.coerce_to_object().ok()?;
    if object.is_array().ok()? {
        return None;
    }
    let reason = |key: &str| -> Option<Option<String>> {
        if !object.has_named_property(key).ok()? {
            return Some(None);
        }
        let v: JsUnknown = object.get_named_property(key).ok()?;
        if v.get_type().ok()? != ValueType::String {
            return None;
        }
        let text = v.coerce_to_string().ok()?.into_utf8().ok()?.as_str().ok()?.to_string();
        (!text.trim().is_empty()).then_some(Some(text))
    };
    match (reason("fail")?, reason("undecidable")?) {
        (Some(why), None) => Some(Said::Fail(why)),
        (None, Some(why)) => Some(Said::Undecidable(why)),
        _ => None,
    }
}

/// The two ways a host can hand over a photo. They differ in exactly two
/// readings, and in nothing else.
#[derive(Clone, Copy, PartialEq)]
enum Seen {
    /// `values`: an observation. A missing key was not looked at, and `null`
    /// is the fact "this is Absent".
    Observed,
    /// `value`: the value itself. Nothing is unobserved, so a missing key is
    /// Absent — and `null` is free to be the value null.
    Whole,
}

/// JSON → one photo value, consuming the parsed tree (strings move, not copy).
/// No markers: an object is always a record.
fn abs(v: Value, seen: Seen) -> AbsVal {
    match v {
        Value::String(s) => AbsVal::Known(Atom::Str(s)),
        // serde_json holds no NaN or infinity, so every number has an f64.
        Value::Number(n) => n.as_f64().map_or(AbsVal::Unknown, AbsVal::num),
        Value::Bool(b) => AbsVal::bool(b),
        Value::Null if seen == Seen::Whole => AbsVal::Known(Atom::Null),
        Value::Null => AbsVal::Absent,
        Value::Array(xs) => AbsVal::Array(xs.into_iter().map(|x| abs(x, seen)).collect()),
        Value::Object(m) => {
            let members = m.into_iter().map(|(k, v)| (k, abs(v, seen))).collect();
            match seen {
                Seen::Observed => AbsVal::Record(members),
                Seen::Whole => AbsVal::Whole(members),
            }
        }
    }
}

/// Mark one path Unknown. Unknown is a fact about the *observation*, so it
/// lives outside the value tree and cannot collide with a real key.
fn set_unknown(
    values: &mut BTreeMap<String, AbsVal>,
    path: &str,
) -> std::result::Result<(), String> {
    let conflict = || format!("`{path}` is listed both as a value and as unknown");
    let mut segs = path.split('.');
    let head = segs
        .next()
        .filter(|s| !s.is_empty())
        .ok_or("empty unknown path")?;
    let rest: Vec<&str> = segs.collect();
    let Some((leaf, mids)) = rest.split_last() else {
        return match values.entry(head.into()) {
            Entry::Vacant(e) => {
                e.insert(AbsVal::Unknown);
                Ok(())
            }
            Entry::Occupied(_) => Err(conflict()),
        };
    };
    // The write under this path was observed, so its parent Record exists.
    let mut cur = values
        .entry(head.into())
        .or_insert_with(|| AbsVal::Record(BTreeMap::new()));
    for seg in mids {
        cur = match cur {
            AbsVal::Record(m) | AbsVal::Whole(m) => m
                .entry((*seg).into())
                .or_insert_with(|| AbsVal::Record(BTreeMap::new())),
            AbsVal::Array(xs) => seg
                .parse::<usize>()
                .ok()
                .and_then(|i| xs.get_mut(i))
                .ok_or_else(|| format!("`{path}`: no element `{seg}`"))?,
            _ => return Err(format!("`{path}`: `{seg}` is under a value, not a record")),
        };
    }
    match cur {
        AbsVal::Record(m) | AbsVal::Whole(m) => match m.entry((*leaf).into()) {
            Entry::Vacant(e) => {
                e.insert(AbsVal::Unknown);
                Ok(())
            }
            Entry::Occupied(_) => Err(conflict()),
        },
        AbsVal::Array(_) => Err(format!(
            "`{path}`: an array element already has a value in `values`; mark the whole array, or a field of a record inside it"
        )),
        _ => Err(format!("`{path}`: parent is a value, not a record")),
    }
}

/// `{ "values": {…}, "unknown": ["path", …] }` — an observation; or
/// `{ "value": {…}, "unknown": ["path", …] }` — the whole value, less the parts
/// the host could not hand over. Any other top-level key is an error: a photo
/// in the wrong shape would otherwise read as all-unobserved and score green.
fn photo(json: &str) -> Result<ValueCtx> {
    let Value::Object(mut top) =
        serde_json::from_str(json).map_err(|e| reason(format!("photo is not JSON: {e}")))?
    else {
        return Err(reason("photo must be an object"));
    };
    let (values, seen) = match (top.remove("values"), top.remove("value")) {
        (Some(_), Some(_)) => {
            return Err(reason(
                "photo has both `values` and `value`; it is an observation or a whole value, not both",
            ))
        }
        (None, None) => (Map::new(), Seen::Observed),
        (Some(Value::Object(m)), None) => (m, Seen::Observed),
        (None, Some(Value::Object(m))) => (m, Seen::Whole),
        (Some(_), None) => return Err(reason("photo `values` must be an object")),
        (None, Some(_)) => return Err(reason("photo `value` must be an object")),
    };
    let unknown = match top.remove("unknown") {
        None => Vec::new(),
        Some(Value::Array(xs)) => xs,
        Some(_) => return Err(reason("photo `unknown` must be an array of paths")),
    };
    if let Some(stray) = top.keys().next() {
        return Err(reason(format!(
            "photo has key `{stray}`; expected only `values` or `value`, and `unknown`"
        )));
    }

    let mut ctx = ValueCtx {
        whole: seen == Seen::Whole,
        ..ValueCtx::default()
    };
    for (field, v) in values {
        ctx.values.insert(field, abs(v, seen));
    }
    for path in unknown {
        let Value::String(path) = path else {
            return Err(reason("photo `unknown` entries must be strings"));
        };
        set_unknown(&mut ctx.values, &path).map_err(reason)?;
    }
    Ok(ctx)
}

#[napi(object)]
pub struct JsFinding {
    /// `"fail"` or `"undecidable"` — never collapsed into a boolean.
    pub kind: String,
    pub schema: String,
    pub field: String,
    pub message: String,
}

#[napi(object)]
pub struct JsReport {
    /// True when nothing is **Known-illegal**. Undecidable findings do not
    /// clear this flag and do not set it.
    pub ok: bool,
    pub findings: Vec<JsFinding>,
}

/// A Schema compiled once. Patterns compile here; host names become ids here.
#[napi]
pub struct Conformance {
    schema: Schema,
    names: Vec<String>,
}

#[napi]
impl Conformance {
    /// `refineNames` are the domain names this host promises to implement. A
    /// name the schema cites but this list omits is a **build error** — the
    /// Schema is never quietly built without it.
    ///
    /// A name in `refineNames` is `string → boolean`, called for one string and
    /// for each string of a list. A name in `valueRefineNames` is
    /// `value → boolean`, called once with the whole Known value at its field.
    #[napi(constructor)]
    pub fn new(
        schema_json: String,
        refine_names: Vec<String>,
        value_refine_names: Option<Vec<String>>,
    ) -> Result<Self> {
        // A schema nests as deep as the thing it describes. The frontend that
        // wrote it bounds that depth; the parser's own limit is for input it
        // cannot trust.
        let mut text = serde_json::Deserializer::from_str(&schema_json);
        text.disable_recursion_limit();
        let data = <SchemaData as serde::Deserialize>::deserialize(&mut text)
            .map_err(|e| napi::Error::from_reason(format!("schema is not SchemaData: {e}")))?;
        let mut refines = Refines::new();
        for (id, name) in refine_names.iter().enumerate() {
            refines = refines.with(name, refine_score(move |s| call_host(id, Arg::Str(s))));
        }
        let mut names = refine_names;
        for name in value_refine_names.unwrap_or_default() {
            if names.contains(&name) {
                return Err(reason(format!("refine `{name}` is promised twice")));
            }
            let id = names.len();
            refines = refines.with(
                &name,
                refine_score_on::<Known>(move |v| call_host(id, Arg::Whole(v))),
            );
            names.push(name);
        }
        let schema = data
            .build(&refines)
            .map_err(|e| napi::Error::from_reason(e.to_string()))?;
        Ok(Self { schema, names })
    }

    #[napi]
    pub fn eval(&self, env: Env, photo_json: String, impls: Option<JsObject>) -> Result<JsReport> {
        let ctx = photo(&photo_json)?;

        // What is wrong with the caller's wiring throws; it is not a fact about
        // the photo. Only value-dependent answers become a Score.
        let mut table = Vec::with_capacity(self.names.len());
        for name in &self.names {
            let obj = impls.as_ref().ok_or_else(|| {
                reason(format!(
                    "schema cites refine `{name}` but eval got no impls"
                ))
            })?;
            if !obj.has_named_property(name)? {
                return Err(reason(format!("no implementation for refine `{name}`")));
            }
            let f = obj
                .get_named_property::<JsFunction>(name)
                .map_err(|_| reason(format!("impl for refine `{name}` is not a function")))?;
            table.push(f);
        }

        let report = {
            let _guard = HostGuard::install(env, table);
            eval_schema(&self.schema, &ctx, None)
        };

        let ok = report.ok();
        Ok(JsReport {
            ok,
            findings: report
                .findings
                .into_iter()
                .map(|f| JsFinding {
                    kind: match f.kind {
                        FindingKind::Fail => "fail".into(),
                        FindingKind::Undecidable => "undecidable".into(),
                    },
                    schema: f.schema,
                    field: f.field,
                    message: f.message,
                })
                .collect(),
        })
    }
}
