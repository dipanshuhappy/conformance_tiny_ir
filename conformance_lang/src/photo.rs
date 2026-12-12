//! JSON → photo. The host contract, in its one home:
//!
//! ```json
//! { "values": { "kind": "hi", "name": null }, "unknown": ["report.code"] }
//! { "value":  { "kind": "hi", "note": null }, "unknown": ["at"] }
//! ```
//!
//! `values` is an **observation**: a missing key was not looked at, and `null`
//! is the fact "this is Absent". `value` is the value itself: nothing is
//! unobserved, a missing key is Absent — and `null` is free to be the value
//! null. `unknown` lists paths that are there and could not be handed over.
//! A photo in the wrong shape is an error, never read as all-unobserved: that
//! would score green on a Schema that could never have gone red.

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::absval::{AbsVal, Atom};
use crate::ir::ValueCtx;

/// The two ways a photo hands over a value. They differ in exactly two
/// readings, and in nothing else.
#[derive(Clone, Copy, PartialEq)]
enum Seen {
    Observed,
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
fn set_unknown(values: &mut BTreeMap<String, AbsVal>, path: &str) -> Result<(), String> {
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

impl ValueCtx {
    /// Read a photo from JSON — `{ "values": … }` or `{ "value": … }`, with
    /// `unknown` paths. Any other shape is an error, with the reason.
    pub fn from_json(json: &str) -> Result<ValueCtx, String> {
        let Value::Object(mut top) =
            serde_json::from_str(json).map_err(|e| format!("photo is not JSON: {e}"))?
        else {
            return Err("photo must be an object".into());
        };
        let (values, seen) = match (top.remove("values"), top.remove("value")) {
            (Some(_), Some(_)) => {
                return Err(
                    "photo has both `values` and `value`; it is an observation or a whole value, not both"
                        .into(),
                )
            }
            (None, None) => (Map::new(), Seen::Observed),
            (Some(Value::Object(m)), None) => (m, Seen::Observed),
            (None, Some(Value::Object(m))) => (m, Seen::Whole),
            (Some(_), None) => return Err("photo `values` must be an object".into()),
            (None, Some(_)) => return Err("photo `value` must be an object".into()),
        };
        let unknown = match top.remove("unknown") {
            None => Vec::new(),
            Some(Value::Array(xs)) => xs,
            Some(_) => return Err("photo `unknown` must be an array of paths".into()),
        };
        if let Some(stray) = top.keys().next() {
            return Err(format!(
                "photo has key `{stray}`; expected only `values` or `value`, and `unknown`"
            ));
        }

        // Seat laws. A ghost name (`#…`) is derived from its writer; a
        // message that spells one is mis-wired, and wiring errors are loud.
        // And one path is one place: a flat dotted key beside its prefix key
        // would be two seats, resolved only by precedence — refused instead.
        for key in values.keys() {
            if key.starts_with('#') {
                return Err(format!(
                    "`{key}`: `#` names a ghost, which a message cannot write"
                ));
            }
            for (i, _) in key.match_indices('.') {
                if values.contains_key(&key[..i]) {
                    return Err(format!(
                        "`{key}` and `{}` are two seats for one path; a path denotes one place",
                        &key[..i]
                    ));
                }
            }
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
                return Err("photo `unknown` entries must be strings".into());
            };
            if path.starts_with('#') {
                return Err(format!(
                    "`{path}`: `#` names a ghost, which a message cannot write"
                ));
            }
            set_unknown(&mut ctx.values, &path)?;
        }
        Ok(ctx)
    }
}
