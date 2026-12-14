//! A transition is one photo: `joined([pre, data, post])`, each part from an
//! existing camera. `post.amount = pre.amount − data.amount` needs no
//! arithmetic in Eval — an Observe step computes the expectation and writes
//! it as a ghost under its writer-derived namespace; the rule is `eq_field`.
//!
//! This is the drain-bug class with hand-fed bytes. The Mollusk camera
//! (`solana_mollusk`) feeds the same shape from real execution — see
//! `solana_mollusk/tests/spl_transfer_drain.rs`; the schema and the step
//! are the same there.

use conformance_lang::{
    eq_field, eval_schema, joined, one_of, pred_eq, when, Atom, Fact, FindingKind, GhostNs,
    Invariant, Partial, Schema, Slot, ValueCtx,
};
use solana_observe::{account_field, observe_account, path_field, Codec, Codecs};

/// A toy vault: `amount: u64` at 0, `owner: Pubkey` at 8, `state: u8` at 40.
fn vault() -> (Schema, Codecs) {
    let schema = Schema {
        name: "Vault".into(),
        width: Some(41),
        fields: vec![
            account_field("amount", 0, 8, vec![]),
            account_field("owner", 8, 32, vec![]),
            account_field("state", 40, 1, vec![one_of(&["1", "2"])]),
        ],
        rewrites: vec![],
        rest: None,
    };
    let codecs = [
        ("amount", Codec::U64Le),
        ("owner", Codec::Pubkey),
        ("state", Codec::U8),
    ]
    .into_iter()
    .collect();
    (schema, codecs)
}

fn vault_bytes(amount: u64, owner: u8, state: u8) -> Vec<u8> {
    let mut b = vec![0u8; 41];
    b[0..8].copy_from_slice(&amount.to_le_bytes());
    b[8..40].fill(owner);
    b[40] = state;
    b
}

fn expect_ns() -> GhostNs {
    GhostNs::derive("withdraw expected-amount v1")
}

/// The Observe step: reads `pre.amount` and `data.amount` through the joined
/// photo, writes the expectation as a ghost. Unreadable → writes nothing.
fn expect_amount(ctx: ValueCtx) -> ValueCtx {
    let read = |part: &str, member: &str| -> Option<u64> {
        match ctx.read(part) {
            Slot::Present(Partial::Object(m)) => match m.read(member) {
                Slot::Present(Partial::Scalar(Atom::Str(s))) => s.parse().ok(),
                _ => None,
            },
            _ => None,
        }
    };
    match (read("pre", "amount"), read("data", "amount")) {
        (Some(pre), Some(take)) if pre >= take => {
            ctx.ghost(&expect_ns(), "amount", Fact::Lit((pre - take).to_string()))
        }
        _ => ctx,
    }
}

/// The transition schema: amount drains by exactly `data.amount`, the owner
/// is frozen, and a Frozen (state 2) vault may not change its amount at all.
fn withdraw_schema() -> Schema {
    Schema {
        name: "Vault.withdraw".into(),
        width: None,
        fields: vec![
            path_field("post.amount", vec![eq_field(&expect_ns().key("amount"))]),
            path_field("post.owner", vec![eq_field("pre.owner")]),
            path_field(
                "post.amount",
                vec![when(
                    pred_eq("pre.state", "2"),
                    Invariant::CmpField(conformance_lang::CmpOp::Eq, "pre.amount".into()),
                )],
            ),
        ],
        rewrites: vec![],
        rest: None,
    }
}

fn txn(pre: &[u8], take: u64, post: &[u8]) -> ValueCtx {
    let (schema, codecs) = vault();
    expect_amount(
        joined([
            ("pre", observe_account(&schema, &codecs, pre)),
            (
                "data",
                ValueCtx::default().lit("amount", take.to_string()),
            ),
            ("post", observe_account(&schema, &codecs, post)),
        ])
        .expect("three parts, three names"),
    )
}

fn verdict(ctx: &ValueCtx) -> (usize, usize) {
    let report = eval_schema(&withdraw_schema(), ctx, None);
    (
        report.fails().count(),
        report
            .findings
            .iter()
            .filter(|f| f.kind == FindingKind::Undecidable)
            .count(),
    )
}

/// The planted bug: the program paid out but forgot to subtract.
#[test]
fn a_withdraw_that_does_not_drain_fails() {
    let ctx = txn(&vault_bytes(1000, 7, 1), 50, &vault_bytes(1000, 7, 1));
    let report = eval_schema(&withdraw_schema(), &ctx, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "post.amount");
    assert!(
        fails[0].message.contains("950"),
        "the expectation is in the reason: {}",
        fails[0].message
    );
}

#[test]
fn an_honest_withdraw_passes() {
    let ctx = txn(&vault_bytes(1000, 7, 1), 50, &vault_bytes(950, 7, 1));
    assert_eq!(verdict(&ctx), (0, 0));
}

/// The stolen-vault class rides along: same photo, one more `eq_field`.
#[test]
fn an_owner_change_fails_even_when_the_math_is_right() {
    let ctx = txn(&vault_bytes(1000, 7, 1), 50, &vault_bytes(950, 9, 1));
    let report = eval_schema(&withdraw_schema(), &ctx, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "post.owner");
}

/// Frozen vault: the state machine gates on `pre.state` through the record.
#[test]
fn a_frozen_vault_may_not_drain() {
    let ctx = txn(&vault_bytes(1000, 7, 2), 50, &vault_bytes(950, 7, 2));
    let report = eval_schema(&withdraw_schema(), &ctx, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert!(
        fails[0].message.contains("pre.amount"),
        "{}",
        fails[0].message
    );
}

/// Pre unreadable (the camera never got the account): nothing of `pre.*` was
/// observed, the ghost is not written, and every rule that needs pre stays
/// open — never a guess.
#[test]
fn an_unreadable_pre_leaves_the_rule_open() {
    let (schema, codecs) = vault();
    let ctx = expect_amount(
        joined([
            ("pre", ValueCtx::default()), // looked at nothing
            ("data", ValueCtx::default().lit("amount", "50")),
            ("post", observe_account(&schema, &codecs, &vault_bytes(950, 7, 1))),
        ])
        .unwrap(),
    );
    let (fails, open) = verdict(&ctx);
    assert_eq!(fails, 0, "no guess");
    assert!(open >= 2, "drain and frozen-owner rules are open, got {open}");
}

/// Truncated pre bytes are not a hole: the camera looked, and the data
/// surely ends before `owner`. Absent against a present owner is a real
/// difference — a Fail, not a shrug.
#[test]
fn a_truncated_pre_is_absent_not_unknown() {
    let ctx = txn(&vault_bytes(1000, 7, 1)[..4], 50, &vault_bytes(950, 7, 1));
    let report = eval_schema(&withdraw_schema(), &ctx, None);
    assert!(
        report
            .fails()
            .any(|f| f.field == "post.owner" && f.message.contains("absent")),
        "{}",
        report.fail_summary()
    );
}
