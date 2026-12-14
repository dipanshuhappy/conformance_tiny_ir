//! Two bug classes that live in a **sequence** of real SPL Token
//! transactions, not in any one of them — run by LiteSVM, photographed by the
//! trace camera, scored by the same Eval.
//!
//! - **Window** (`prev`): the watched account never gains between steps —
//!   `post.amount ≤ prev.amount`, an ordinary `le_field` on the part the
//!   camera seats. A deposit mid-trace Fails on exactly that step.
//! - **History** (folded ghost): a closed account must stay closed —
//!   `resurrected_after_close ∈ {"false"}` on the trace summary. A close, then
//!   a re-create + re-initialize at the same address, Fails.
//!
//! What the camera cannot see stays open: step 0 has no `prev`, a failed
//! transaction seats no `post`, a trace that never closes has no answer.

use litesvm::LiteSVM;
use litesvm_token::spl_token::instruction::{close_account, initialize_account, mint_to, transfer};
use litesvm_token::{CreateAccount, CreateMint, MintTo, TOKEN_ID};
use solana_address::Address;
use solana_instruction::Instruction;
use solana_keypair::Keypair;
use solana_litesvm::{close_resurrection_ns, observe_trace, Trace, RESURRECTED_AFTER_CLOSE};
use solana_observe::spl::{spl_token_account_schema, ACCOUNT_LEN};
use solana_observe::{path_field, Codec, Codecs, Layout};
use solana_signer::Signer;
use solana_system_interface::instruction::create_account;
use solana_transaction::Transaction;
use tiny_ir::{eval_schema, le_field, one_of, FindingKind, Partial, Schema, Slot, ValueCtx};

/// A token account with a balance, a mint, and somewhere to send tokens.
struct World {
    svm: LiteSVM,
    payer: Keypair,
    mint: Address,
    /// The watched account's keypair: re-creating at the same address needs it.
    source_kp: Keypair,
    source: Address,
    dest: Address,
}

fn world() -> World {
    let mut svm = LiteSVM::new();
    let payer = Keypair::new();
    svm.airdrop(&payer.pubkey(), 10_000_000_000)
        .expect("airdrop");
    let mint = CreateMint::new(&mut svm, &payer)
        .decimals(0)
        .send()
        .expect("mint");
    let source_kp = Keypair::new();
    let source = CreateAccount::new(&mut svm, &payer, &mint)
        .account_kp(source_kp.insecure_clone())
        .send()
        .expect("source");
    let dest = CreateAccount::new(&mut svm, &payer, &mint)
        .send()
        .expect("dest");
    MintTo::new(&mut svm, &payer, &mint, &source, 1000)
        .send()
        .expect("mint 1000");
    World {
        svm,
        payer,
        mint,
        source_kp,
        source,
        dest,
    }
}

impl World {
    fn tx(&self, ixs: &[Instruction], extra: &[&Keypair]) -> Transaction {
        let mut signers = vec![&self.payer];
        signers.extend_from_slice(extra);
        Transaction::new_signed_with_payer(
            ixs,
            Some(&self.payer.pubkey()),
            &signers,
            self.svm.latest_blockhash(),
        )
    }

    /// SPL Transfer `amount` out of the watched account.
    fn withdraw(&self, amount: u64) -> Transaction {
        let ix = transfer(
            &TOKEN_ID,
            &self.source,
            &self.dest,
            &self.payer.pubkey(),
            &[],
            amount,
        )
        .expect("transfer ix");
        self.tx(&[ix], &[])
    }

    /// SPL MintTo `amount` into the watched account — a deposit.
    fn deposit(&self, amount: u64) -> Transaction {
        let ix = mint_to(
            &TOKEN_ID,
            &self.mint,
            &self.source,
            &self.payer.pubkey(),
            &[],
            amount,
        )
        .expect("mint_to ix");
        self.tx(&[ix], &[])
    }

    /// SPL CloseAccount on the watched account (balance must be 0).
    fn close(&self) -> Transaction {
        let me = self.payer.pubkey();
        let ix = close_account(&TOKEN_ID, &self.source, &me, &me, &[]).expect("close ix");
        self.tx(&[ix], &[])
    }

    /// System CreateAccount + SPL InitializeAccount at the watched address.
    /// (Not InitializeAccount3: that would be byte-for-byte the setup's
    /// transaction, and the ledger refuses a replay — `AlreadyProcessed`.)
    fn recreate(&self) -> Transaction {
        let lamports = self.svm.minimum_balance_for_rent_exemption(ACCOUNT_LEN);
        let create = create_account(
            &self.payer.pubkey(),
            &self.source,
            lamports,
            ACCOUNT_LEN as u64,
            &TOKEN_ID,
        );
        let init = initialize_account(&TOKEN_ID, &self.source, &self.mint, &self.payer.pubkey())
            .expect("init ix");
        self.tx(&[create, init], &[&self.source_kp])
    }

    fn run(&mut self, txs: Vec<Transaction>) -> Trace {
        let (schema, codecs) = account_view();
        let (layouts, data_codecs) = data_layout();
        let source = self.source;
        observe_trace(
            &mut self.svm,
            txs,
            &source,
            &TOKEN_ID,
            &schema,
            &codecs,
            &data_codecs,
            &layouts,
        )
        .expect("four parts, four names")
    }
}

/// The shipped SPL account schema, with `amount` read as a **number**: order
/// is about numbers (`le_field`), and the shipped decoding is a string.
fn account_view() -> (Schema, Codecs) {
    let (schema, mut codecs) = spl_token_account_schema();
    codecs.0.insert("amount".into(), Codec::U64LeNum);
    (schema, codecs)
}

/// SPL Transfer / MintTo data: `[tag] ++ amount u64 LE` (CloseAccount is the
/// tag alone: its amount reads Absent).
fn data_layout() -> (Vec<(String, Layout)>, Codecs) {
    let layouts = vec![
        ("discriminator".to_string(), Layout::Fixed(1)),
        ("amount".to_string(), Layout::Fixed(8)),
    ];
    let codecs = [("discriminator", Codec::U8), ("amount", Codec::U64LeNum)]
        .into_iter()
        .collect();
    (layouts, codecs)
}

/// Window: the watched account never gains.
fn never_gains() -> Schema {
    Schema {
        name: "trace window: post.amount <= prev.amount".into(),
        width: None,
        fields: vec![path_field("post.amount", vec![le_field("prev.amount")])],
        rewrites: vec![],
        rest: None,
    }
}

/// History: a closed account stays closed.
fn stays_closed() -> Schema {
    Schema {
        name: "trace history: no resurrection after close".into(),
        width: None,
        fields: vec![path_field(
            &close_resurrection_ns().key(RESURRECTED_AFTER_CLOSE),
            vec![one_of(&["false"])],
        )],
        rewrites: vec![],
        rest: None,
    }
}

fn member<'a>(ctx: &'a ValueCtx, part: &str, name: &str) -> Option<&'a Slot> {
    match ctx.read(part) {
        Slot::Present(Partial::Object(m)) => m.fields.get(name),
        _ => None,
    }
}

fn num(n: f64) -> Slot {
    Slot::num(n)
}

/// (fails, undecidable) of `schema` on one photo.
fn verdict(schema: &Schema, ctx: &ValueCtx) -> (usize, usize) {
    let report = eval_schema(schema, ctx, None);
    let open = report
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::Undecidable)
        .count();
    (report.fails().count(), open)
}

fn ghost(trace: &Trace) -> Option<&Slot> {
    trace
        .summary
        .root
        .fields
        .get(&close_resurrection_ns().key(RESURRECTED_AFTER_CLOSE))
}

#[test]
fn the_history_ghost_is_a_ghost() {
    assert!(close_resurrection_ns()
        .key(RESURRECTED_AFTER_CLOSE)
        .starts_with('#'));
}

/// Withdraw 50, withdraw 100: every post ≤ prev. Step 0 has no `prev`, so its
/// window rule is open — honest, not a Pass and not a Fail.
#[test]
fn a_withdraw_only_trace_never_gains() {
    let mut w = world();
    let txs = vec![w.withdraw(50), w.withdraw(100)];
    let trace = w.run(txs);
    assert_eq!(trace.steps.len(), 2);

    let first = &trace.steps[0];
    assert!(!first.root.fields.contains_key("prev"), "step 0 has no prev");
    assert_eq!(
        member(first, "post", "amount"),
        Some(&num(950.0)),
        "SPL really ran"
    );
    assert_eq!(verdict(&never_gains(), first), (0, 1), "open, not guessed");

    let second = &trace.steps[1];
    assert_eq!(member(second, "prev", "amount"), Some(&num(950.0)));
    assert_eq!(member(second, "post", "amount"), Some(&num(850.0)));
    assert_eq!(member(second, "data", "amount"), Some(&num(100.0)));
    // In a closed ledger nothing runs between steps: prev is the pre photo.
    assert_eq!(second.root.fields.get("prev"), second.root.fields.get("pre"));
    assert_eq!(verdict(&never_gains(), second), (0, 0));
}

/// Withdraw 50, a MintTo of 200 lands, withdraw 100: exactly the deposit step
/// Fails, and the reason names both amounts.
#[test]
fn a_mid_trace_deposit_fails_on_that_step() {
    let mut w = world();
    let txs = vec![w.withdraw(50), w.deposit(200), w.withdraw(100)];
    let trace = w.run(txs);

    let fails: Vec<(usize, String, String)> = trace
        .steps
        .iter()
        .enumerate()
        .flat_map(|(i, step)| {
            eval_schema(&never_gains(), step, None)
                .fails()
                .map(|f| (i, f.field.clone(), f.message.clone()))
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(fails.len(), 1, "{fails:?}");
    let (step, field, message) = &fails[0];
    assert_eq!(*step, 1, "the deposit step");
    assert_eq!(field, "post.amount");
    assert!(
        message.contains("1150") && message.contains("950"),
        "both amounts are in the reason: {message}"
    );
}

/// Withdraw 50, an overdraw SPL refuses, withdraw 100: the failed step seats
/// no `post`; the next step's `prev` is the last good post (950). No Fail.
#[test]
fn a_failed_middle_step_seats_no_post_and_prev_skips_it() {
    let mut w = world();
    let txs = vec![w.withdraw(50), w.withdraw(5000), w.withdraw(100)];
    let trace = w.run(txs);

    let failed = &trace.steps[1];
    assert!(!failed.root.fields.contains_key("post"), "no post on failure");
    assert_eq!(member(failed, "prev", "amount"), Some(&num(950.0)));
    assert_eq!(
        verdict(&never_gains(), failed),
        (0, 1),
        "open, never a guess"
    );

    let after = &trace.steps[2];
    assert_eq!(
        after.root.fields.get("prev"),
        trace.steps[0].root.fields.get("post"),
        "prev is the last post the camera seated"
    );
    assert_eq!(member(after, "post", "amount"), Some(&num(850.0)));
    assert_eq!(verdict(&never_gains(), after), (0, 0));
    assert!(ghost(&trace).is_none(), "nothing closed");
}

/// A trace that never closes: the history question never arose. No ghost;
/// the rule on it is open — never a "false" the camera did not see.
#[test]
fn a_trace_without_a_close_leaves_history_open() {
    let mut w = world();
    let txs = vec![w.withdraw(50), w.withdraw(100)];
    let trace = w.run(txs);
    assert!(ghost(&trace).is_none());
    assert_eq!(verdict(&stays_closed(), &trace.summary), (0, 1));
}

/// Drain, close last: closed and stayed closed → "false" → Pass.
#[test]
fn closing_last_stays_closed() {
    let mut w = world();
    let txs = vec![w.withdraw(1000), w.close()];
    let trace = w.run(txs);
    let closed = &trace.steps[1];
    assert!(
        closed.root.fields.contains_key("post"),
        "SPL closed it: the post is seated"
    );
    assert_eq!(
        member(closed, "post", "amount"),
        Some(&Slot::Absent),
        "gone"
    );
    assert_eq!(ghost(&trace), Some(&Slot::known("false")));
    assert_eq!(verdict(&stays_closed(), &trace.summary), (0, 0));
}

/// Drain, close, then re-create + re-initialize the same address: the account
/// is alive after its close → "true" → exactly one Fail, on the ghost key.
#[test]
fn a_resurrected_account_fails_the_history_rule() {
    let mut w = world();
    let txs = vec![w.withdraw(1000), w.close(), w.recreate()];
    let trace = w.run(txs);

    let back = &trace.steps[2];
    assert!(
        !back.root.fields.contains_key("pre"),
        "nothing at the address before"
    );
    assert_eq!(
        member(back, "post", "amount"),
        Some(&num(0.0)),
        "SPL really re-initialized it"
    );
    assert_eq!(ghost(&trace), Some(&Slot::known("true")));

    let report = eval_schema(&stays_closed(), &trace.summary, None);
    let fails: Vec<_> = report.fails().collect();
    assert_eq!(fails.len(), 1, "{}", report.fail_summary());
    let key = close_resurrection_ns().key(RESURRECTED_AFTER_CLOSE);
    assert!(key.starts_with('#'));
    assert_eq!(fails[0].field, key);
    assert!(fails[0].message.contains("true"), "{}", fails[0].message);
}
