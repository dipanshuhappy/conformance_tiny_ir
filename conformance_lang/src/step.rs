//! Observe, composed. A **step** takes one photo and gives one photo per path:
//! `S → [S]`. Three ways to put steps together are all the walk needs.
//!
//! ```text
//! unit        : S → [S]                  -- change nothing, one path
//! then a f    : for each path of a that goes on, f; one that stopped stays
//! or a b      : both, as separate paths  -- an `if`, the arms of a `match`
//! star        : go round until no new photo comes back to the top  -- a loop
//! ```
//!
//! `then` is the bind of a list monad, and the laws in `tests/step.rs` hold it
//! to that: `unit` changes nothing on either side, grouping does not matter,
//! and `then` runs the same on each branch of an `or`. That is what lets a
//! branch, a sequence and a loop mean one thing wherever they are written.
//!
//! None of this is an Invariant or a kind of Eval. It is how one photo of a
//! site is turned into the photos Eval scores. A host-supplied step — a
//! transform, a trace hook — is one more `S → [S]`.

/// Whether a path goes on to the next step. A path that returned, or jumped
/// out of a loop, does not.
pub trait Flow {
    fn goes_on(&self) -> bool {
        true
    }
}

/// Change nothing: the one path it was given.
pub fn unit<S>(state: S) -> Vec<S> {
    vec![state]
}

/// `paths then next`: each path that goes on is run through `next`; a path
/// that stopped is kept as it is, in its place.
pub fn then<S: Flow>(paths: Vec<S>, next: impl Fn(S) -> Vec<S>) -> Vec<S> {
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        if path.goes_on() {
            out.extend(next(path));
        } else {
            out.push(path);
        }
    }
    out
}

/// `a or b`: every path of both, nothing merged. Path split.
pub fn or<S>(mut a: Vec<S>, b: Vec<S>) -> Vec<S> {
    a.extend(b);
    a
}

/// Where a path is after one trip round a loop.
pub enum Trip<S> {
    /// Back at the top, to go round again.
    Again(S),
    /// Out of the loop: the test failed, a `break`, or it stopped inside.
    Out(S),
}

/// A loop, as path split repeated. The photos at the top are collected until
/// a trip brings back one already there (`key` says when two are the same);
/// then every way out has been seen. Nothing is merged: each path that leaves
/// is its own.
///
/// While the photos are finite this ends by itself. A loop that keeps making
/// new ones is cut off at `cap`: the next top, and every path still waiting,
/// are handed to `widen`, which says what is known past that point — which
/// is less, never a guess.
pub fn star<S, K: PartialEq>(
    start: S,
    key: impl Fn(&S) -> K,
    trip: impl Fn(S) -> Vec<Trip<S>>,
    cap: usize,
    widen: impl FnOnce(S, Vec<S>) -> S,
) -> Vec<S> {
    let mut seen: Vec<K> = Vec::new();
    let mut tops = vec![start];
    let mut out = Vec::new();
    while let Some(top) = tops.pop() {
        let k = key(&top);
        if seen.contains(&k) {
            continue;
        }
        if seen.len() == cap {
            let waiting = std::mem::take(&mut tops);
            out.push(widen(top, waiting));
            break;
        }
        seen.push(k);
        for next in trip(top) {
            match next {
                Trip::Again(path) => tops.push(path),
                Trip::Out(path) => out.push(path),
            }
        }
    }
    out
}
