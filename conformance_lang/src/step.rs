//! Observe, composed — `Outcome` (3-valued Game / Modal Transition Systems).
//!
//! A step takes one photo and returns an [`Outcome`]:
//!
//! ```text
//! Empty            dead branch, or a loop with no exit
//! Leaf(S)          one finished photo
//! Must([Outcome])  solid fork (Opponent): a branch on a Schema field (`if m.kind == "hi"`)
//! May([Outcome])   dashed fork (Hidden): an unread branch (`if go()`, `while go()`)
//! ```
//!
//! Scoring an [`Outcome`] lifts single-value Eval by 3-valued minimax:
//! - `Must`: **Fail** if any arm fails; **Pass** only if all arms pass; else **CannotTell**.
//! - `May`: **Pass** if all arms pass; **Fail** if all arms fail; else **CannotTell**.
//!
//! None of this is an Invariant or a second Eval. It is how Observe turns a
//! program's control flow into the photos Eval scores without falsely failing
//! on unread branches.

/// Whether a path goes on to the next step. A path that returned, or jumped
/// out of a loop, does not.
pub trait Flow {
    fn goes_on(&self) -> bool {
        true
    }
}

/// Which kind of branch produced a fork.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Solid arrow (Opponent): branch on a Schema field.
    Must,
    /// Dashed arrow (Hidden): unread condition / opaque choice.
    May,
}

/// A 3-valued program outcome tree (Mixed Powerdomain / 3-valued Game).
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome<T> {
    /// Dead branch, or a back-edge / diverging loop with no finite exit.
    Empty,
    /// One finished photo (or mid-program state).
    Leaf(T),
    /// Solid fork (Opponent): Fail if any arm fails; Pass only if all arms pass.
    Must(Vec<Outcome<T>>),
    /// Dashed fork (Hidden): Pass if all arms pass; Fail if all arms fail; else CannotTell.
    May(Vec<Outcome<T>>),
}

/// The 3-valued minimax verdict of scoring an [`Outcome`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    CannotTell,
    Pass,
    Fail,
}

impl Verdict {
    /// Scott's information order on verdicts: `CannotTell ⊑ Pass`, `CannotTell ⊑ Fail`.
    pub fn leq(self, other: Verdict) -> bool {
        self == Verdict::CannotTell || self == other
    }
}

impl<T> Outcome<T> {
    /// Change nothing: one leaf.
    pub fn unit(x: T) -> Self {
        Outcome::Leaf(x)
    }

    /// Build a `Must` or `May` fork, dropping `Empty` arms, collapsing singletons,
    /// and flattening nested nodes of the same [`Mode`].
    pub fn fork(mode: Mode, items: impl IntoIterator<Item = Outcome<T>>) -> Self {
        let mut flat = Vec::new();
        for item in items {
            match (mode, item) {
                (_, Outcome::Empty) => {}
                (Mode::Must, Outcome::Must(xs)) => flat.extend(xs),
                (Mode::May, Outcome::May(xs)) => flat.extend(xs),
                (_, other) => flat.push(other),
            }
        }
        match flat.len() {
            0 => Outcome::Empty,
            1 => flat.pop().unwrap(),
            _ => match mode {
                Mode::Must => Outcome::Must(flat),
                Mode::May => Outcome::May(flat),
            },
        }
    }

    pub fn must(items: impl IntoIterator<Item = Outcome<T>>) -> Self {
        Self::fork(Mode::Must, items)
    }

    pub fn may(items: impl IntoIterator<Item = Outcome<T>>) -> Self {
        Self::fork(Mode::May, items)
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, Outcome::Empty)
    }

    /// Map every leaf, preserving the `Must` / `May` tree structure.
    pub fn map<U>(self, f: &mut impl FnMut(T) -> U) -> Outcome<U> {
        match self {
            Outcome::Empty => Outcome::Empty,
            Outcome::Leaf(x) => Outcome::Leaf(f(x)),
            Outcome::Must(xs) => Outcome::must(xs.into_iter().map(|o| o.map(f))),
            Outcome::May(xs) => Outcome::may(xs.into_iter().map(|o| o.map(f))),
        }
    }

    /// Monadic bind: run `next` on every leaf, preserving `Must` / `May`.
    pub fn bind<U>(self, next: &impl Fn(T) -> Outcome<U>) -> Outcome<U> {
        match self {
            Outcome::Empty => Outcome::Empty,
            Outcome::Leaf(x) => next(x),
            Outcome::Must(xs) => Outcome::must(xs.into_iter().map(|o| o.bind(next))),
            Outcome::May(xs) => Outcome::may(xs.into_iter().map(|o| o.bind(next))),
        }
    }

    /// Monadic bind respecting [`Flow`]: a leaf that has stopped stays as it is.
    pub fn then(self, next: &impl Fn(T) -> Outcome<T>) -> Outcome<T>
    where
        T: Flow,
    {
        match self {
            Outcome::Empty => Outcome::Empty,
            Outcome::Leaf(x) if x.goes_on() => next(x),
            Outcome::Leaf(x) => Outcome::Leaf(x),
            Outcome::Must(xs) => Outcome::must(xs.into_iter().map(|o| o.then(next))),
            Outcome::May(xs) => Outcome::may(xs.into_iter().map(|o| o.then(next))),
        }
    }

    /// Collect all leaves in left-to-right order (flattening the tree).
    pub fn into_leaves(self) -> Vec<T> {
        let mut out = Vec::new();
        self.collect_leaves(&mut out);
        out
    }

    fn collect_leaves(self, out: &mut Vec<T>) {
        match self {
            Outcome::Empty => {}
            Outcome::Leaf(x) => out.push(x),
            Outcome::Must(xs) | Outcome::May(xs) => {
                for x in xs {
                    x.collect_leaves(out);
                }
            }
        }
    }

    /// Count total leaves in this outcome tree.
    pub fn leaf_count(&self) -> usize {
        match self {
            Outcome::Empty => 0,
            Outcome::Leaf(_) => 1,
            Outcome::Must(xs) | Outcome::May(xs) => xs.iter().map(Outcome::leaf_count).sum(),
        }
    }
}

/// Score an [`Outcome`] by 3-valued minimax (pure verdict, no diagnostics).
pub fn verdict_of<T>(out: &Outcome<T>, score: &impl Fn(&T) -> Verdict) -> Verdict {
    match verdict_inner(out, score) {
        Some(v) => v,
        // No finite exit: never returns an illegal value.
        None => Verdict::Pass,
    }
}

fn verdict_inner<T>(out: &Outcome<T>, score: &impl Fn(&T) -> Verdict) -> Option<Verdict> {
    match out {
        Outcome::Empty => None,
        Outcome::Leaf(x) => Some(score(x)),
        Outcome::Must(xs) => {
            let vs: Vec<Verdict> = xs.iter().filter_map(|o| verdict_inner(o, score)).collect();
            if vs.is_empty() {
                return None;
            }
            if vs.contains(&Verdict::Fail) {
                Some(Verdict::Fail)
            } else if vs.iter().all(|&v| v == Verdict::Pass) {
                Some(Verdict::Pass)
            } else {
                Some(Verdict::CannotTell)
            }
        }
        Outcome::May(xs) => {
            let vs: Vec<Verdict> = xs.iter().filter_map(|o| verdict_inner(o, score)).collect();
            if vs.is_empty() {
                return None;
            }
            if vs.iter().all(|&v| v == Verdict::Pass) {
                Some(Verdict::Pass)
            } else if vs.iter().all(|&v| v == Verdict::Fail) {
                Some(Verdict::Fail)
            } else {
                Some(Verdict::CannotTell)
            }
        }
    }
}

/// Where a path is after one trip round a loop.
pub enum Trip<S> {
    /// Back at the top, to go round again.
    Again(S),
    /// Out of the loop: the test failed, a `break`, or it stopped inside.
    Out(S),
}

/// A loop over [`Outcome`], tracking active ancestors so cycles yield `Empty`
/// while sibling branches reaching the same state both evaluate honestly.
/// Past `cap` total expansions, `widen` forgets what the loop can change.
pub fn star_outcome<S, K: PartialEq>(
    start: S,
    key: &impl Fn(&S) -> K,
    trip: &impl Fn(S) -> Outcome<Trip<S>>,
    cap: usize,
    widen: &impl Fn(S) -> S,
) -> Outcome<S> {
    fn go<S, K: PartialEq>(
        top: S,
        ancestors: &mut Vec<K>,
        steps: &mut usize,
        key: &impl Fn(&S) -> K,
        trip: &impl Fn(S) -> Outcome<Trip<S>>,
        cap: usize,
        widen: &impl Fn(S) -> S,
    ) -> Outcome<S> {
        let k = key(&top);
        if ancestors.contains(&k) {
            return Outcome::Empty;
        }
        if *steps >= cap {
            return Outcome::Leaf(widen(top));
        }
        *steps += 1;
        ancestors.push(k);
        let step_out = trip(top);
        let res = expand(step_out, ancestors, steps, key, trip, cap, widen);
        ancestors.pop();
        res
    }

    fn expand<S, K: PartialEq>(
        out: Outcome<Trip<S>>,
        ancestors: &mut Vec<K>,
        steps: &mut usize,
        key: &impl Fn(&S) -> K,
        trip: &impl Fn(S) -> Outcome<Trip<S>>,
        cap: usize,
        widen: &impl Fn(S) -> S,
    ) -> Outcome<S> {
        match out {
            Outcome::Empty => Outcome::Empty,
            Outcome::Leaf(Trip::Out(s)) => Outcome::Leaf(s),
            Outcome::Leaf(Trip::Again(s)) => go(s, ancestors, steps, key, trip, cap, widen),
            Outcome::Must(xs) => Outcome::must(
                xs.into_iter()
                    .map(|o| expand(o, ancestors, steps, key, trip, cap, widen)),
            ),
            Outcome::May(xs) => Outcome::may(
                xs.into_iter()
                    .map(|o| expand(o, ancestors, steps, key, trip, cap, widen)),
            ),
        }
    }

    let mut ancestors = Vec::new();
    let mut steps = 0;
    go(start, &mut ancestors, &mut steps, key, trip, cap, widen)
}

// ---- Legacy list-monad helpers (kept for direct `Vec<S>` step callers) ----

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

/// A loop, as path split repeated over a flat `Vec<S>`.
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
