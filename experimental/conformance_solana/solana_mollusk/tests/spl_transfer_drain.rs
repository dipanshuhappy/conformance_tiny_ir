//! The drain bug against the **real** SPL Token program: `transition_drain.rs`
//! with Mollusk supplying the `pre` / `post` bytes instead of a hand.
//!
//! Same transition schema, same expectation step: an Observe step reads
//! `pre.amount` and `data.amount` through the joined photo and writes the
//! expected `post.amount` as a ghost; the rule is `eq_field`. No arithmetic in
//! Eval, no verdict in the camera.

use conformance_lang::{
    eq_field, eval_schema, Atom, Fact, FindingKind, GhostNs, Partial, Schema, Slot, ValueCtx,
};
use mollusk_svm::Mollusk;
use mollusk_svm_programs_token::token;
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_mollusk::observe_execution;
use solana_observe::spl::{spl_token_account_schema, ACCOUNT_LEN};
use solana_observe::{observe_packed, path_field, Codec, Codecs, Layout};
use solana_pubkey::Pubkey;
use solana_rent::Rent;

const TRANSFER: u8 = 3;

const MINT: Pubkey = Pubkey::new_from_array([1; 32]);
const OWNER: Pubkey = Pubkey::new_from_array([2; 32]);
const SOURCE: Pubkey = Pubkey::new_from_array([3; 32]);
const DEST: Pubkey = Pubkey::new_from_array([4; 32]);

/// A 165-byte SPL token account, by hand: mint, owner, amount, state = 1
/// (Initialized); every COption tag 0 (None).
fn token_account(amount: u64) -> Account {
    let mut data = vec![0u8; ACCOUNT_LEN];
    data[0..32].copy_from_slice(MINT.as_ref());
    data[32..64].copy_from_slice(OWNER.as_ref());
    data[64..72].copy_from_slice(&amount.to_le_bytes());
    data[108] = 1;
    Account {
        lamports: Rent::default().minimum_balance(ACCOUNT_LEN),
        data,
        owner: token::ID,
        executable: false,
        rent_epoch: 0,
    }
}

fn accounts() -> Vec<(Pubkey, Account)> {
    vec![
        (SOURCE, token_account(1000)),
        (DEST, token_account(0)),
        (
            OWNER,
            Account {
                lamports: 1_000_000_000,
                ..Account::default()
            },
        ),
    ]
}

/// SPL Token `Transfer`, hand-encoded: `[3] ++ amount u64 LE`.
fn transfer(amount: u64, owner_signs: bool) -> Instruction {
    let mut data = vec![TRANSFER];
    data.extend_from_slice(&amount.to_le_bytes());
    Instruction {
        program_id: token::ID,
        accounts: vec![
            AccountMeta::new(SOURCE, false),
            AccountMeta::new(DEST, false),
            AccountMeta::new_readonly(OWNER, owner_signs),
        ],
        data,
    }
}

fn data_layout() -> (Vec<(String, Layout)>, Codecs) {
    let layouts = vec![
        ("discriminator".to_string(), Layout::Fixed(1)),
        ("amount".to_string(), Layout::Fixed(8)),
    ];
    let codecs = [("discriminator", Codec::U8), ("amount", Codec::U64Le)]
        .into_iter()
        .collect();
    (layouts, codecs)
}

fn mollusk() -> Mollusk {
    let mut mollusk = Mollusk::default();
    token::add_program(&mut mollusk);
    mollusk
}

fn expect_ns() -> GhostNs {
    GhostNs::derive("spl transfer expected-amount v1")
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

/// The source drains by exactly `data.amount`; its owner is frozen.
fn transfer_schema() -> Schema {
    Schema {
        name: "spl_token::Transfer.source".into(),
        width: None,
        fields: vec![
            path_field("post.amount", vec![eq_field(&expect_ns().key("amount"))]),
            path_field("post.owner", vec![eq_field("pre.owner")]),
        ],
        rewrites: vec![],
        rest: None,
    }
}

/// Photograph one real execution of `ix`, watching the source account.
fn run(ix: &Instruction) -> ValueCtx {
    let (schema, codecs) = spl_token_account_schema();
    let (layouts, data_codecs) = data_layout();
    observe_execution(
        &mollusk(),
        ix,
        &accounts(),
        &SOURCE,
        &schema,
        &codecs,
        &data_codecs,
        &layouts,
    )
    .expect("three parts, three names")
}

fn member<'a>(ctx: &'a ValueCtx, part: &str, name: &str) -> Option<&'a Slot> {
    match ctx.read(part) {
        Slot::Present(Partial::Object(m)) => m.fields.get(name),
        _ => None,
    }
}

/// (fails, undecidable) on the transfer schema.
fn verdict(ctx: &ValueCtx) -> (usize, usize) {
    let report = eval_schema(&transfer_schema(), ctx, None);
    (
        report.fails().count(),
        report
            .findings
            .iter()
            .filter(|f| f.kind == FindingKind::Undecidable)
            .count(),
    )
}

#[test]
fn the_ghost_is_a_ghost() {
    assert!(expect_ns().key("amount").starts_with('#'));
}

/// Real SPL moves 50: post.amount = 950 = the ghost; the owner is unchanged.
#[test]
fn a_real_transfer_drains_exactly() {
    let ctx = expect_amount(run(&transfer(50, true)));
    assert_eq!(
        member(&ctx, "post", "amount"),
        Some(&Slot::known("950")),
        "the program really ran"
    );
    assert_eq!(
        ctx.read(&expect_ns().key("amount")),
        &Slot::known("950"),
        "the step wrote the expectation"
    );
    // The frozen-owner rule saw two Known owners, and they are equal.
    let owner = member(&ctx, "post", "owner");
    assert!(
        matches!(owner, Some(Slot::Present(Partial::Scalar(_)))),
        "{owner:?}"
    );
    assert_eq!(owner, member(&ctx, "pre", "owner"));
    assert_eq!(verdict(&ctx), (0, 0));
}

/// The planted bug: the photo of the instruction claims 60 while the program
/// executed 50. The expectation (1000 − 60 = 940) disagrees with what the
/// real program wrote (950) — exactly one Fail, on `post.amount`.
#[test]
fn a_lying_instruction_photo_fails_on_the_drain() {
    let executed = transfer(50, true);
    let claimed = {
        let (layouts, data_codecs) = data_layout();
        observe_packed(&data_codecs, &layouts, &transfer(60, true).data)
    };
    // Reseat the `data` part with the doctored photo (last write wins).
    let ctx = expect_amount(run(&executed).record("data", claimed.root.fields));
    assert_eq!(
        member(&ctx, "post", "amount"),
        Some(&Slot::known("950")),
        "the program really ran the honest 50"
    );
    let report = eval_schema(&transfer_schema(), &ctx, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    assert_eq!(fails[0].field, "post.amount");
    assert!(
        fails[0].message.contains("940"),
        "the expectation is in the reason: {}",
        fails[0].message
    );
}

/// The owner did not sign: real SPL refuses, there is no `post` part, and the
/// drain rule stays open — the expectation exists, the outcome does not.
#[test]
fn a_failed_execution_leaves_the_rule_open() {
    let ctx = expect_amount(run(&transfer(50, false)));
    assert!(!ctx.root.fields.contains_key("post"), "no post part on failure");
    assert!(ctx.root.fields.contains_key(&expect_ns().key("amount")));
    let (fails, open) = verdict(&ctx);
    assert_eq!(fails, 0, "no guess");
    assert!(open >= 1, "the drain rule is open, got {open}");
}

/// Overdraw (2000 > 1000): SPL refuses; no post, no ghost; open, never Fail.
#[test]
fn an_overdraw_leaves_the_rule_open() {
    let ctx = expect_amount(run(&transfer(2000, true)));
    assert!(!ctx.root.fields.contains_key("post"), "no post part on failure");
    let (fails, open) = verdict(&ctx);
    assert_eq!(fails, 0, "no guess");
    assert!(open >= 1, "the drain rule is open, got {open}");
}

/// The watched account was not handed to the camera: no `pre` part, no
/// error; the drain rule is open.
#[test]
fn an_unwatched_pre_seats_no_pre() {
    let (schema, codecs) = spl_token_account_schema();
    let (layouts, data_codecs) = data_layout();
    let stranger = Pubkey::new_from_array([9; 32]);
    let ctx = observe_execution(
        &mollusk(),
        &transfer(50, true),
        &accounts(),
        &stranger,
        &schema,
        &codecs,
        &data_codecs,
        &layouts,
    )
    .expect("a missing account is not wiring");
    assert!(!ctx.root.fields.contains_key("pre"));
    assert!(!ctx.root.fields.contains_key("post"));
    assert!(ctx.root.fields.contains_key("data"));
    let (fails, open) = verdict(&expect_amount(ctx));
    assert_eq!(fails, 0);
    assert!(open >= 1, "got {open}");
}
