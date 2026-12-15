//! The laws of Observe, composed. A step takes one photo and gives one photo
//! per path; `then`, `or` and `star` put steps together. The walker is built on
//! them, so these laws are what make "a branch", "a sequence" and "a loop" mean
//! the same thing wherever they appear.
//!
//! The state here is a small stand-in for a photo: a number, and whether the
//! path has stopped (returned, or jumped out of a loop).

use conformance_lang::step::{or, star, then, unit, Flow, Trip};

#[derive(Clone, Debug, PartialEq)]
struct S {
    n: i64,
    stopped: bool,
}

impl Flow for S {
    fn goes_on(&self) -> bool {
        !self.stopped
    }
}

fn s(n: i64) -> S {
    S { n, stopped: false }
}

fn stop(n: i64) -> S {
    S { n, stopped: true }
}

/// Steps to compose: one path, two paths, none, and one that stops.
fn add(k: i64) -> impl Fn(S) -> Vec<S> {
    move |x| vec![s(x.n + k)]
}
fn fork(x: S) -> Vec<S> {
    vec![s(x.n * 2), s(x.n * 2 + 1)]
}
fn drop_odd(x: S) -> Vec<S> {
    if x.n % 2 == 0 { vec![x] } else { vec![] }
}
fn stop_big(x: S) -> Vec<S> {
    vec![if x.n > 4 { stop(x.n) } else { x }]
}

fn starts() -> Vec<Vec<S>> {
    vec![vec![], vec![s(1)], vec![s(2), s(3)], vec![s(1), stop(9), s(4)]]
}

type StepFn = fn(S) -> Vec<S>;
fn steps() -> Vec<(&'static str, StepFn)> {
    vec![("fork", fork), ("drop_odd", drop_odd), ("stop_big", stop_big), ("unit", unit)]
}

#[test]
fn unit_then_a_step_is_the_step() {
    for (name, f) in steps() {
        for n in [0, 3, 7] {
            assert_eq!(then(unit(s(n)), f), f(s(n)), "{name} on {n}");
        }
    }
}

#[test]
fn a_step_then_unit_is_the_step() {
    for m in starts() {
        assert_eq!(then(m.clone(), unit), m);
    }
}

#[test]
fn then_does_not_care_how_it_is_grouped() {
    for m in starts() {
        for (fname, f) in steps() {
            for (gname, g) in steps() {
                let left = then(then(m.clone(), f), g);
                let right = then(m.clone(), |x| then(f(x), g));
                assert_eq!(left, right, "{fname} then {gname} on {m:?}");
            }
        }
    }
}

#[test]
fn a_path_that_stopped_is_not_run_on() {
    assert_eq!(then(vec![stop(5)], add(100)), vec![stop(5)]);
    assert_eq!(then(vec![s(1), stop(5)], add(100)), vec![s(101), stop(5)]);
}

#[test]
fn or_keeps_every_path_and_then_runs_on_each() {
    let (a, b) = (vec![s(1), s(2)], vec![s(3)]);
    assert_eq!(or(a.clone(), b.clone()), vec![s(1), s(2), s(3)]);
    assert_eq!(or(vec![], b.clone()), b, "no path is the unit of or");
    // then distributes over or: a branch, then the rest, is the rest on each branch
    for (name, f) in steps() {
        assert_eq!(then(or(a.clone(), b.clone()), f), or(then(a.clone(), f), then(b.clone(), f)), "{name}");
    }
}

/// A loop over n: double it while it is under 20; leave when the test fails.
fn doubling(x: S) -> Vec<Trip<S>> {
    if x.n < 20 { vec![Trip::Again(s(x.n * 2))] } else { vec![Trip::Out(x)] }
}

#[test]
fn star_runs_until_the_test_fails() {
    let out = star(s(3), |x| x.n, doubling, 32, |top, _| top);
    assert_eq!(out, vec![s(24)]);
}

#[test]
fn star_with_a_test_that_fails_at_once_is_one_pass() {
    let leave = |x: S| vec![Trip::Out(x)];
    assert_eq!(star(s(7), |x| x.n, leave, 32, |top, _| top), vec![s(7)]);
}

/// A body that may go round again or leave, at every trip — like `while go()`.
/// Every value reached at the top leaves once, and a value seen before is not
/// gone round again: the loop ends on a cycle.
#[test]
fn star_ends_on_a_cycle_and_leaves_from_every_photo_it_reached() {
    let mod5 = |x: S| vec![Trip::Out(x.clone()), Trip::Again(s((x.n + 2) % 5))];
    let mut out: Vec<i64> = star(s(0), |x| x.n, mod5, 32, |top, _| top).into_iter().map(|x| x.n).collect();
    out.sort();
    assert_eq!(out, vec![0, 1, 2, 3, 4]);
}

/// A path that stops inside the body leaves the loop as it is.
#[test]
fn star_keeps_a_path_that_stopped_inside() {
    let body = |x: S| if x.n == 4 { vec![Trip::Out(stop(x.n))] } else { vec![Trip::Again(s(x.n + 1))] };
    assert_eq!(star(s(1), |x| x.n, body, 32, |top, _| top), vec![stop(4)]);
}

/// A loop that keeps making new photos is cut off, and what it would have
/// done is handed to `widen` — never guessed at, never lost.
#[test]
fn star_past_the_cap_widens_instead_of_running_forever() {
    let forever = |x: S| vec![Trip::Again(s(x.n + 1))];
    let out = star(s(0), |x| x.n, forever, 10, |top, rest| S { n: -1 - top.n - rest.len() as i64, stopped: false });
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].n, -11, "the cut-off top (10), and nothing else waiting");
}

// ---- Outcome (3-valued Game / MTS) laws & Core Definitional Interpreter ----

use std::collections::BTreeMap;
use conformance_lang::core::{eval_core, Cond, Core, Jump, Rhs, Target};
use conformance_lang::step::{star_outcome, verdict_of, Mode, Outcome, Verdict};
use conformance_lang::{msg_toy_schema, Fact, ValueCtx};

#[test]
fn outcome_monad_and_minimax_laws_hold() {
    let inc = |x: S| Outcome::unit(s(x.n + 1));
    let split_must = |x: S| Outcome::must([Outcome::unit(s(x.n)), Outcome::unit(s(x.n + 10))]);
    let split_may = |x: S| Outcome::may([Outcome::unit(s(x.n)), Outcome::unit(stop(x.n + 100))]);

    // Left and right unit
    assert_eq!(Outcome::unit(s(3)).then(&split_must), split_must(s(3)));
    assert_eq!(split_may(s(3)).then(&Outcome::unit), split_may(s(3)));
    // Associativity
    let m = Outcome::may([Outcome::unit(s(1)), Outcome::must([Outcome::unit(s(2)), Outcome::unit(stop(9))])]);
    assert_eq!(
        m.clone().then(&split_must).then(&inc),
        m.then(&|x| split_must(x).then(&inc))
    );

    // 3-valued minimax laws
    let id = |v: &Verdict| *v;
    assert_eq!(verdict_of(&Outcome::Empty, &id), Verdict::Pass);
    assert_eq!(
        verdict_of(&Outcome::must([Outcome::unit(Verdict::Fail), Outcome::unit(Verdict::Pass)]), &id),
        Verdict::Fail
    );
    assert_eq!(
        verdict_of(&Outcome::may([Outcome::unit(Verdict::Fail), Outcome::unit(Verdict::Pass)]), &id),
        Verdict::CannotTell
    );
    assert_eq!(
        verdict_of(&Outcome::may([Outcome::unit(Verdict::Fail), Outcome::unit(Verdict::Fail)]), &id),
        Verdict::Fail
    );
    assert_eq!(
        verdict_of(&Outcome::may([Outcome::unit(Verdict::Pass), Outcome::unit(Verdict::Pass)]), &id),
        Verdict::Pass
    );
    // Nested game: Hidden [ Opponent [Fail, Pass], Opponent [Pass, Pass] ] = CannotTell
    let nested = Outcome::may([
        Outcome::must([Outcome::unit(Verdict::Fail), Outcome::unit(Verdict::Pass)]),
        Outcome::must([Outcome::unit(Verdict::Pass), Outcome::unit(Verdict::Pass)]),
    ]);
    assert_eq!(verdict_of(&nested, &id), Verdict::CannotTell);
    // Nested game: Opponent [ Hidden [Fail, Fail], Pass ] = Fail
    let forced = Outcome::must([
        Outcome::may([Outcome::unit(Verdict::Fail), Outcome::unit(Verdict::Fail)]),
        Outcome::unit(Verdict::Pass),
    ]);
    assert_eq!(verdict_of(&forced, &id), Verdict::Fail);

    // Minimax monotonicity: sharpening any leaf (CannotTell -> Pass|Fail) never flips Pass <-> Fail.
    let all_v = [Verdict::CannotTell, Verdict::Pass, Verdict::Fail];
    for mode in [Mode::Must, Mode::May] {
        for &a in &all_v {
            for &b in &all_v {
                let coarse = verdict_of(&Outcome::fork(mode, [Outcome::unit(a), Outcome::unit(b)]), &id);
                for &a2 in &all_v {
                    for &b2 in &all_v {
                        if a.leq(a2) && b.leq(b2) {
                            let sharp = verdict_of(&Outcome::fork(mode, [Outcome::unit(a2), Outcome::unit(b2)]), &id);
                            assert!(
                                coarse.leq(sharp),
                                "{mode:?}({a:?},{b:?})={coarse:?} flipped to {sharp:?} on ({a2:?},{b2:?})"
                            );
                        }
                    }
                }
            }
        }
    }
}

/// Two sibling branches reaching the same loop head both evaluate honestly
/// (ancestor stack pops on exit), while a true cycle yields `Empty`.
#[test]
fn star_outcome_handles_cycles_and_shared_sibling_states() {
    let trip = |x: S| {
        if x.n == 0 {
            // Two sibling `May` branches both step to state 1
            Outcome::may([Outcome::unit(Trip::Again(s(1))), Outcome::unit(Trip::Again(s(1)))])
        } else {
            // State 1 either leaves as Fail(1) or cycles back to 1
            Outcome::may([Outcome::unit(Trip::Out(x.clone())), Outcome::unit(Trip::Again(s(1)))])
        }
    };
    let out = star_outcome(s(0), &|x| x.n, &trip, 16, &|x| x);
    // Both sibling arms reach Out(1); cycling back to 1 yields Empty -> verdict is Fail!
    assert_eq!(verdict_of(&out, &|x| if x.n == 1 { Verdict::Fail } else { Verdict::Pass }), Verdict::Fail);
}

#[test]
fn core_definitional_interpreter_scores_must_may_loops_and_calls() {
    let schema = msg_toy_schema();
    let mut fns = BTreeMap::new();
    fns.insert(
        "clear_name".into(),
        Core::Seq(vec![Core::write("name", Fact::Absent), Core::Jump(Jump::Return)]),
    );

    // 1. `if kind == "hi" { clear_name() }` (Must) -> Fail
    let must_bug = Core::Branch(
        Mode::Must,
        vec![
            Core::Seq(vec![
                Core::Assume(Cond::FieldEq("kind".into(), "hi".into())),
                Core::Call("clear_name".into()),
            ]),
            Core::Seq(vec![
                Core::Assume(Cond::FieldNe("kind".into(), "hi".into())),
                Core::skip(),
            ]),
        ],
    );
    let (v, r) = eval_core(&schema, &fns, &must_bug, ValueCtx::default(), "must_bug");
    assert_eq!(v, Verdict::Fail, "{:?}", r.findings);
    assert!(r.fails().any(|f| f.field == "name"));

    // 2. `if secret() { kind="hi"; name=None } else { kind="bye"; name=None }` (May) -> CannotTell
    let may_mixed = Core::Branch(
        Mode::May,
        vec![
            Core::Seq(vec![Core::write("kind", Fact::Lit("hi".into())), Core::write("name", Fact::Absent)]),
            Core::Seq(vec![Core::write("kind", Fact::Lit("bye".into())), Core::write("name", Fact::Absent)]),
        ],
    );
    let (v, r) = eval_core(&schema, &fns, &may_mixed, ValueCtx::default(), "may_mixed");
    assert_eq!(v, Verdict::CannotTell, "{:?}", r.findings);
    assert!(r.ok(), "mixed May never falsely fails: {:?}", r.findings);

    // 3. `if secret() { kind="hi"; name=None } else { kind="nope" }` (May, both bad) -> Fail
    let may_both_bad = Core::Branch(
        Mode::May,
        vec![
            Core::Seq(vec![Core::write("kind", Fact::Lit("hi".into())), Core::write("name", Fact::Absent)]),
            Core::write("kind", Fact::Lit("nope".into())),
        ],
    );
    let (v, r) = eval_core(&schema, &fns, &may_both_bad, ValueCtx::default(), "may_both_bad");
    assert_eq!(v, Verdict::Fail, "{:?}", r.findings);
    assert!(!r.ok());

    // 4. Loop with `Break` that fixes `name` -> Pass
    let fixing_loop = Core::Seq(vec![
        Core::write("kind", Fact::Lit("hi".into())),
        Core::write("name", Fact::Absent),
        Core::Loop {
            label: None,
            body: Box::new(Core::Seq(vec![
                Core::write("name", Fact::Lit("Ada".into())),
                Core::Jump(Jump::Break(None)),
            ])),
        },
    ]);
    let (v, r) = eval_core(&schema, &fns, &fixing_loop, ValueCtx::default(), "fixing_loop");
    assert_eq!(v, Verdict::Pass, "{:?}", r.findings);
    assert!(r.findings.is_empty());

    // 5. `Write(All, Reset)` wipes prior fields
    let reset_prog = Core::Seq(vec![
        Core::write("kind", Fact::Lit("nope".into())),
        Core::reset(),
        Core::write("kind", Fact::Lit("bye".into())),
    ]);
    let (v, _) = eval_core(&schema, &fns, &reset_prog, ValueCtx::default(), "reset");
    assert_eq!(v, Verdict::Pass);

    // 6. `CopyField` copies slot
    let copy_prog = Core::Seq(vec![
        Core::write("kind", Fact::Lit("hi".into())),
        Core::Write(Target::Field("name".into()), Rhs::CopyField("kind".into())),
    ]);
    let (v, _) = eval_core(&schema, &fns, &copy_prog, ValueCtx::default(), "copy");
    assert_eq!(v, Verdict::Pass);
}
