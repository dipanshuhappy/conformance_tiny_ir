//! A transition is **one photo**. `joined` seats pre / post / data as named
//! parts of one `ValueCtx`, and every existing rule closes over it: `when`
//! reads `pre.*` through the record, `eq_field` compares across parts, and a
//! computed relation is a **ghost** — written by an Observe step under its
//! writer-derived `#…` name, compared by Eval like any other place.
//!
//! No new Eval arm exists for any of this. That is the point.

use conformance_lang::{
    eq_field, eval_schema, joined, one_of, pred_eq, when, AbsVal, Atom, Fact, Field, FindingKind,
    GhostNs, Invariant, Locator, Schema, ValueCtx,
};

fn field(name: &str, invariants: Vec<Invariant>) -> Field {
    Field {
        name: name.into(),
        locator: Locator::Path(name.into()),
        invariants,
        wire: None,
    }
}

fn schema(fields: Vec<Field>) -> Schema {
    Schema {
        name: "Txn".into(),
        width: None,
        fields,
        rewrites: vec![],
        rest: None,
    }
}

fn verdict(s: &Schema, ctx: &ValueCtx) -> (usize, usize) {
    let report = eval_schema(s, ctx, None);
    let fails = report.fails().count();
    let open = report
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::Undecidable)
        .count();
    (fails, open)
}

/// A snapshot (whole) seats as `Whole`; an observation seats as `Record` —
/// so can't-tell survives the join.
#[test]
fn joined_keeps_each_parts_way_of_seeing() {
    let pre = ValueCtx {
        whole: true,
        ..ValueCtx::default()
    }
    .lit("owner", "A1");
    let data = ValueCtx::default().lit("amount", "50");
    let txn = joined([("pre", pre), ("data", data)]).expect("wiring is fine");
    assert_eq!(
        txn.values["pre"],
        AbsVal::Whole([("owner".to_string(), AbsVal::known("A1"))].into()),
    );
    assert_eq!(
        txn.values["data"],
        AbsVal::Record([("amount".to_string(), AbsVal::known("50"))].into()),
    );
    // The joined photo itself is an observation: an unseated name is
    // unobserved, never Absent — a ghost not yet written must stay open.
    assert!(!txn.whole);
}

/// Frozen field: `post.owner == pre.owner` — an ordinary `eq_field` across
/// parts, nested resolution already in the kernel.
#[test]
fn a_frozen_field_is_one_eq_field_across_parts() {
    let s = schema(vec![field("post.owner", vec![eq_field("pre.owner")])]);
    let good = joined([
        ("pre", ValueCtx::default().lit("owner", "A1")),
        ("post", ValueCtx::default().lit("owner", "A1")),
    ])
    .unwrap();
    assert_eq!(verdict(&s, &good), (0, 0));
    let stolen = joined([
        ("pre", ValueCtx::default().lit("owner", "A1")),
        ("post", ValueCtx::default().lit("owner", "Mallory")),
    ])
    .unwrap();
    assert_eq!(verdict(&s, &stolen).0, 1, "ownership changed; that is the bug");
}

/// The state machine: a predicate reads `pre.state` *through* the joined
/// record — the same resolution comparisons already have.
#[test]
fn a_predicate_reads_through_a_joined_record() {
    let s = schema(vec![field(
        "post.state",
        vec![when(
            pred_eq("pre.state", "Open"),
            one_of(&["Open", "Cancelled"]),
        )],
    )]);
    let filled = joined([
        ("pre", ValueCtx::default().lit("state", "Open")),
        ("post", ValueCtx::default().lit("state", "Filled")),
    ])
    .unwrap();
    assert_eq!(verdict(&s, &filled).0, 1, "Open may not become Filled");

    let cancelled = joined([
        ("pre", ValueCtx::default().lit("state", "Open")),
        ("post", ValueCtx::default().lit("state", "Cancelled")),
    ])
    .unwrap();
    assert_eq!(verdict(&s, &cancelled), (0, 0));

    // pre was Filled: the gate does not hold, whatever post is.
    let ungated = joined([
        ("pre", ValueCtx::default().lit("state", "Filled")),
        ("post", ValueCtx::default().lit("state", "Whatever")),
    ])
    .unwrap();
    assert_eq!(verdict(&s, &ungated), (0, 0));
}

/// Honesty through the join: an observed record without the member keeps the
/// gate open; a whole record without it surely lacks it.
#[test]
fn an_unread_pre_keeps_the_gate_open_never_a_guess() {
    let s = schema(vec![field(
        "post.state",
        vec![when(pred_eq("pre.state", "Open"), one_of(&["Cancelled"]))],
    )]);
    // Observed pre, state not looked at → cannot tell.
    let unread = joined([
        ("pre", ValueCtx::default().lit("other", "x")),
        ("post", ValueCtx::default().lit("state", "Filled")),
    ])
    .unwrap();
    assert_eq!(verdict(&s, &unread), (0, 1));
    // Whole pre without state → state is surely absent → the gate is false.
    let pre_whole = ValueCtx {
        whole: true,
        ..ValueCtx::default()
    }
    .lit("other", "x");
    let absent = joined([
        ("pre", pre_whole),
        ("post", ValueCtx::default().lit("state", "Filled")),
    ])
    .unwrap();
    assert_eq!(verdict(&s, &absent), (0, 0));
}

/// A `OneOf` inside a record is not split into paths (splitting is top-level);
/// the predicate must still never guess: decided only when every member
/// agrees.
#[test]
fn a_one_of_inside_a_record_decides_only_when_all_members_agree() {
    let s = schema(vec![field(
        "post.state",
        vec![when(pred_eq("pre.state", "Open"), one_of(&["Cancelled"]))],
    )]);
    let mixed = joined([
        (
            "pre",
            ValueCtx::default().one_of("state", ["Open", "Filled"]),
        ),
        ("post", ValueCtx::default().lit("state", "Filled")),
    ])
    .unwrap();
    assert_eq!(verdict(&s, &mixed), (0, 1), "could be either; cannot tell");
    let none = joined([
        (
            "pre",
            ValueCtx::default().one_of("state", ["Filled", "Closed"]),
        ),
        ("post", ValueCtx::default().lit("state", "Whatever")),
    ])
    .unwrap();
    assert_eq!(verdict(&s, &none), (0, 0), "no member opens the gate");
}

/// `joined` is a disjoint union: a place has exactly one writer, and the
/// clash is wiring — it throws, it does not resolve quietly.
#[test]
fn joined_refuses_a_second_writer_and_ghost_names() {
    let two = joined([
        ("pre", ValueCtx::default()),
        ("pre", ValueCtx::default()),
    ]);
    assert!(two.unwrap_err().contains("one writer"), "duplicate prefix");
    let dotted = joined([("pre.x", ValueCtx::default())]);
    assert!(dotted.unwrap_err().contains("one segment"), "dotted prefix");
    let ghost = joined([("#abc", ValueCtx::default())]);
    assert!(ghost.unwrap_err().contains("ghost"), "sigil is reserved");
}

/// A ghost namespace is derived from its writer: same descriptor, same name;
/// different writer, different name — squatting is impossible by construction.
#[test]
fn a_ghost_namespace_is_named_by_its_writer() {
    let a = GhostNs::derive("expect-step v1");
    let b = GhostNs::derive("expect-step v1");
    let c = GhostNs::derive("someone else");
    assert_eq!(a.key("amount"), b.key("amount"));
    assert_ne!(a.key("amount"), c.key("amount"));
    assert!(a.key("amount").starts_with('#'), "{}", a.key("amount"));
    assert!(a.id().starts_with("sha256:"));
}

/// The drain bug, end to end, with no arithmetic in Eval: an Observe step
/// computes `pre.amount − data.amount` and writes the ghost; the rule is one
/// `eq_field` against it. Planted bug Fails; honest program Passes;
/// unreadable pre cannot tell.
#[test]
fn the_drain_bug_is_caught_without_an_eval_calculator() {
    let ns = GhostNs::derive("withdraw expected-amount v1");
    // The consumer's Observe step: photo in, photo out. Computes only when
    // both sides are readable; otherwise writes nothing — the rule stays open.
    let expect = |ctx: ValueCtx| -> ValueCtx {
        let read = |part: &str, member: &str| -> Option<u64> {
            match ctx.values.get(part)? {
                AbsVal::Whole(m) | AbsVal::Record(m) => match m.get(member)? {
                    AbsVal::Known(Atom::Str(s)) => s.parse().ok(),
                    _ => None,
                },
                _ => None,
            }
        };
        match (read("pre", "amount"), read("data", "amount")) {
            (Some(pre), Some(take)) if pre >= take => {
                let left = (pre - take).to_string();
                ctx.ghost(&ns, "amount", Fact::Lit(left))
            }
            _ => ctx,
        }
    };
    let s = schema(vec![field(
        "post.amount",
        vec![eq_field(&ns.key("amount"))],
    )]);

    let txn = |pre: u64, take: u64, post: u64| {
        expect(
            joined([
                ("pre", ValueCtx::default().lit("amount", pre.to_string())),
                ("data", ValueCtx::default().lit("amount", take.to_string())),
                ("post", ValueCtx::default().lit("amount", post.to_string())),
            ])
            .unwrap(),
        )
    };

    // The planted bug: the program forgot to subtract.
    let (fails, _) = verdict(&s, &txn(1000, 50, 1000));
    assert_eq!(fails, 1, "1000 ≠ 950: the drain, caught");
    // The honest program.
    assert_eq!(verdict(&s, &txn(1000, 50, 950)), (0, 0));
    // Pre unreadable: the step writes nothing; open, never a guess.
    let blind = expect(
        joined([
            ("data", ValueCtx::default().lit("amount", "50")),
            ("post", ValueCtx::default().lit("amount", "1000")),
        ])
        .unwrap(),
    );
    assert_eq!(verdict(&s, &blind), (0, 1));
}
