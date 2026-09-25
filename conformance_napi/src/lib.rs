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
    eval_schema, fail, pass, refine_score, undecidable, AbsVal, FindingKind, Refines, Schema,
    SchemaData, Score, ValueCtx,
};
use napi::{Env, JsFunction, JsObject, Result, ValueType};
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

/// `a → Score`, across the boundary. What depends on **this value** is a Score:
/// the host threw or answered a non-boolean for it → Undecidable. Setup errors
/// never reach here — `eval` throws on them before scoring.
fn call_host(id: usize, value: &str) -> Score {
    let lent = Lent(HOST.with(|h| h.try_borrow_mut().ok().and_then(|mut h| h.take())));
    let Some(host) = lent.0.as_ref() else {
        return undecidable("host refines are not reachable from this call");
    };
    let Some(f) = host.impls.get(id) else {
        return undecidable(format!("host refine #{id} is out of range"));
    };
    let arg = match host.env.create_string(value) {
        Ok(a) => a,
        Err(e) => return undecidable(format!("could not pass the value to the host: {e}")),
    };
    let returned = match f.call(None, &[arg]) {
        Ok(v) => v,
        Err(e) => return undecidable(format!("host refine threw: {e}")),
    };
    // A host that answers `undefined` has not said Fail. Coercing here is
    // how Unknown silently becomes Fail, so require a real boolean.
    match returned.get_type() {
        Ok(ValueType::Boolean) => {}
        Ok(other) => return undecidable(format!("host refine answered {other:?}, not a boolean")),
        Err(e) => return undecidable(format!("host refine answer unreadable: {e}")),
    }
    match returned.coerce_to_bool().and_then(|b| b.get_value()) {
        Ok(true) => pass(),
        Ok(false) => fail(format!("= {value:?}")),
        Err(e) => undecidable(format!("host refine answer unreadable: {e}")),
    }
}

/// JSON → one photo value, consuming the parsed tree (strings move, not copy).
/// No markers: an object is always a Record.
fn abs(v: Value) -> std::result::Result<AbsVal, String> {
    Ok(match v {
        Value::String(s) => AbsVal::Known(s),
        Value::Null => AbsVal::Absent,
        Value::Array(xs) => AbsVal::Array(
            xs.into_iter()
                .map(abs)
                .collect::<std::result::Result<_, _>>()?,
        ),
        Value::Object(m) => AbsVal::Record(
            m.into_iter()
                .map(|(k, v)| Ok((k, abs(v)?)))
                .collect::<std::result::Result<_, String>>()?,
        ),
        other => return Err(format!("not a photo value: {other}")),
    })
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
            AbsVal::Record(m) => m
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
        AbsVal::Record(m) => match m.entry((*leaf).into()) {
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

/// `{ "values": {…}, "unknown": ["path", …] }`. Any other top-level key is an
/// error: a photo in the wrong shape would otherwise read as all-unobserved
/// and score green.
fn photo(json: &str) -> Result<ValueCtx> {
    let Value::Object(mut top) =
        serde_json::from_str(json).map_err(|e| reason(format!("photo is not JSON: {e}")))?
    else {
        return Err(reason("photo must be an object"));
    };
    let values = match top.remove("values") {
        None => Map::new(),
        Some(Value::Object(m)) => m,
        Some(_) => return Err(reason("photo `values` must be an object")),
    };
    let unknown = match top.remove("unknown") {
        None => Vec::new(),
        Some(Value::Array(xs)) => xs,
        Some(_) => return Err(reason("photo `unknown` must be an array of paths")),
    };
    if let Some(stray) = top.keys().next() {
        return Err(reason(format!(
            "photo has key `{stray}`; expected only `values` and `unknown`"
        )));
    }

    let mut ctx = ValueCtx::default();
    for (field, v) in values {
        ctx.values.insert(field, abs(v).map_err(reason)?);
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
    #[napi(constructor)]
    pub fn new(schema_json: String, refine_names: Vec<String>) -> Result<Self> {
        let data: SchemaData = serde_json::from_str(&schema_json)
            .map_err(|e| napi::Error::from_reason(format!("schema is not SchemaData: {e}")))?;
        let mut refines = Refines::new();
        for (id, name) in refine_names.iter().enumerate() {
            refines = refines.with(name, refine_score(move |s| call_host(id, s)));
        }
        let schema = data
            .build(&refines)
            .map_err(|e| napi::Error::from_reason(e.to_string()))?;
        Ok(Self {
            schema,
            names: refine_names,
        })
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
