//! Seams (c) re-init / identity and (d) state after a close marker, on the
//! real 2020 ELF. Each sequence runs through `solana_litesvm::observe_trace`
//! (one joined photo per transaction: `pre` / `data` / `post` / `prev`); the
//! folds here read those photos and write ghosts; the rules are ordinary
//! `one_of` / `eq_field` on them.

use serum_demo::{market_schema, SERUM_DEX_V1};
use serum_lifecycle::world::{
    cancel_by_client_id, initialize_market, new_order_bid, send, World, PROGRAM, SETTLE_FUNDS,
};
use serum_lifecycle::{
    after_close_fold, after_close_ns, deprecated_policy_schema, exit_open_after_close_schema,
    identity_frozen_schema, listed_market, listing_photo, mainnet_markets,
    no_move_after_close_schema, protocol_schema, reinit_fold, reinit_ns, reinit_schema, sides_ns,
    sides_schema, sides_step, v1_schema, Marker, DISABLE_AUTHORITY, EXIT_REFUSED_AFTER_CLOSE,
    MOVED_AFTER_CLOSE, REINIT_ACCEPTED,
};
use solana_address::Address;
use solana_instruction::error::InstructionError;
use solana_instruction::AccountMeta;
use solana_litesvm::{close_resurrection_ns, observe_trace, Trace, RESURRECTED_AFTER_CLOSE};
use solana_observe::{observe_account, path_field, Codec, Codecs, Layout};
use solana_transaction::Transaction;
use solana_transaction_error::TransactionError;
use tiny_ir::{eval_schema, one_of, AbsVal, CheckReport, FindingKind, Schema, ValueCtx};

fn fail_fields(label: &str, report: &CheckReport) -> Vec<String> {
    for f in report.fails() {
        eprintln!("[{label}] FAIL {}: {}", f.field, f.message);
    }
    report.fails().map(|f| f.field.clone()).collect()
}

fn undecided(report: &CheckReport) -> Vec<String> {
    report
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::Undecidable)
        .map(|f| f.field.clone())
        .collect()
}

/// The market, photographed by serum_demo's V1 schema, around each tx.
fn trace(world: &mut World, txs: Vec<Transaction>) -> Trace {
    let (schema, codecs) = v1_schema(&[SERUM_DEX_V1]);
    let data_codecs: Codecs = [("version", Codec::U8), ("tag", Codec::U32Le)]
        .into_iter()
        .collect();
    let layouts = vec![
        ("version".to_string(), Layout::Fixed(1)),
        ("tag".to_string(), Layout::Fixed(4)),
    ];
    let market = world.market;
    observe_trace(
        &mut world.svm,
        txs,
        &market,
        &PROGRAM,
        &schema,
        &codecs,
        &data_codecs,
        &layouts,
    )
    .expect("four parts, four names")
}

fn accepted(t: &Trace) -> Vec<bool> {
    t.steps
        .iter()
        .map(|s| s.values.contains_key("post"))
        .collect()
}

fn init_tx(world: &mut World, coin_lot: u64, pc_lot: u64) -> Transaction {
    let data = initialize_market(coin_lot, pc_lot, world.nonce);
    let accounts = world.init_accounts();
    world.tx(data, accounts, &[])
}

/// `ctx.values[name]` as its own photo (a part of a step).
fn part(step: &ValueCtx, name: &str) -> ValueCtx {
    match step.values.get(name) {
        Some(AbsVal::Record(m)) | Some(AbsVal::Whole(m)) => ValueCtx {
            values: m.clone(),
            ..ValueCtx::default()
        },
        other => panic!("no part {name}: {other:?}"),
    }
}

// ------------------------------------------------------------ (c) re-init

/// Region-1. InitializeMarket twice at one address: the program refuses the
/// second (`Custom(25)`, in its padding check: the head is no longer zero).
/// The fold answers `reinit_accepted = false`; the rule passes. The refused
/// step has no `post`, so the identity law there has nothing to score.
#[test]
fn elf_refuses_reinit_over_an_initialized_market() {
    let mut world = World::new(380);
    let txs = vec![init_tx(&mut world, 100, 10), init_tx(&mut world, 1000, 1)];
    let t = trace(&mut world, txs);
    assert_eq!(accepted(&t), [true, false]);

    let summary = reinit_fold(&t);
    assert_eq!(
        summary.values.get(&reinit_ns().key(REINIT_ACCEPTED)),
        Some(&AbsVal::known("false"))
    );
    let report = eval_schema(&reinit_schema(), &summary, None);
    assert!(report.ok() && report.findings.is_empty(), "{report:?}");

    let report = eval_schema(&identity_frozen_schema(), &t.steps[1], None);
    assert!(report.ok());
    assert_eq!(
        undecided(&report).len(),
        13,
        "no post: every identity slot open"
    );

    let accounts = world.init_accounts();
    let data = initialize_market(1000, 1, world.nonce);
    let (err, _) = send(&mut world.svm, data, accounts, &[]).expect_err("re-init");
    assert_eq!(
        err,
        TransactionError::InstructionError(0, InstructionError::Custom(25))
    );
}

/// Red: the laws can fail. The market's bytes — and its four queues and
/// slabs, which InitializeMarket also checks — are zeroed **by hand** between
/// two traces (a mock: no Serum instruction closes or zeroes them), and
/// the ELF then accepts InitializeMarket again with new lot sizes. The fold
/// says `reinit_accepted = true`; the identity law, on the photo that joins
/// the last seen state (`prev`) with the new `post`, fails on both lot sizes.
#[test]
fn reinit_and_identity_laws_go_red_on_a_resurrected_market() {
    let mut world = World::new(380);
    let first = init_tx(&mut world, 100, 10);
    let t1 = trace(&mut world, vec![first]);
    for key in [
        world.market,
        world.req_q,
        world.event_q,
        world.bids,
        world.asks,
    ] {
        let len = world.data(&key).len();
        world.plant(&key, 0, &vec![0; len]);
    }
    let second = init_tx(&mut world, 1000, 1);
    let t2 = trace(&mut world, vec![second]);
    assert_eq!((accepted(&t1), accepted(&t2)), (vec![true], vec![true]));

    let both = Trace {
        steps: t1.steps.iter().chain(&t2.steps).cloned().collect(),
        summary: ValueCtx::default(),
    };
    let report = eval_schema(&reinit_schema(), &reinit_fold(&both), None);
    assert_eq!(
        fail_fields("reinit", &report),
        [reinit_ns().key(REINIT_ACCEPTED)]
    );

    let photo = tiny_ir::joined([
        ("prev", part(&t1.steps[0], "post")),
        ("pre", part(&t2.steps[0], "pre")),
        ("post", part(&t2.steps[0], "post")),
    ])
    .expect("three names");
    let report = eval_schema(&identity_frozen_schema(), &photo, None);
    assert_eq!(
        fail_fields("identity", &report),
        ["post.coin_lot_size", "post.pc_lot_size"]
    );
}

/// Region-1. A second market cannot be initialized over another market's
/// live queues and slabs (same padding check, `Custom(25)`).
#[test]
fn elf_refuses_a_second_market_over_live_queues() {
    let mut a = World::new(380);
    a.init().expect("init A");
    let b = World::new(380);
    // B's own market and vaults, A's req_q / event_q / bids / asks.
    for (key, acct) in [b.market, b.coin_vault, b.pc_vault, b.coin_mint, b.pc_mint]
        .into_iter()
        .map(|k| (k, b.svm.get_account(&k).expect("b account")))
    {
        a.svm.set_account(key, acct).expect("copy");
    }
    let mut accounts = b.init_accounts();
    for (i, key) in [(1, a.req_q), (2, a.event_q), (3, a.bids), (4, a.asks)] {
        accounts[i] = AccountMeta::new(key, false);
    }
    let (err, _) = send(
        &mut a.svm,
        initialize_market(100, 10, b.nonce),
        accounts,
        &[],
    )
    .expect_err("queues already initialized");
    assert_eq!(
        err,
        TransactionError::InstructionError(0, InstructionError::Custom(25))
    );
}

/// Golden for the identity step: all 54 mainnet markets have two vaults and
/// two mints.
#[test]
fn every_mainnet_market_has_two_sides() {
    for f in mainnet_markets() {
        let schema = protocol_schema(&f.owner, f.data.len()).expect("schema");
        let ctx = sides_step(f.photo(&schema));
        let report = eval_schema(&sides_schema(), &ctx, None);
        assert!(
            report.ok() && report.findings.is_empty(),
            "{}: {report:?}",
            f.pubkey
        );
    }
}

/// Region-2 finding. InitializeMarket accepts **one** token account as both
/// the coin vault and the pc vault, and one mint as both sides. The market
/// passes serum_demo's whole protocol schema; the sides law fails twice.
#[test]
fn elf_accepts_one_vault_and_one_mint_for_both_sides() {
    let mut world = World::new(380);
    let mut accounts = world.init_accounts();
    accounts[6] = AccountMeta::new(world.coin_vault, false);
    accounts[8] = AccountMeta::new_readonly(world.coin_mint, false);
    send(
        &mut world.svm,
        initialize_market(100, 10, world.nonce),
        accounts,
        &[],
    )
    .expect("the program accepts a one-sided market");
    let data = world.data(&world.market);
    let photo = observe_account(&market_schema().0, &market_schema().1, &data)
        .put("address", tiny_ir::Fact::Lit(world.market.to_string()))
        .put("owner_program", tiny_ir::Fact::Lit(SERUM_DEX_V1.into()));
    let report = eval_schema(&market_schema().0, &photo, None);
    assert!(report.ok() && report.findings.is_empty(), "{report:?}");

    let ns = sides_ns();
    let report = eval_schema(&sides_schema(), &sides_step(photo), None);
    assert_eq!(
        fail_fields("sides", &report),
        [ns.key("vaults_distinct"), ns.key("mints_distinct")]
    );
}

/// The CloseResurrection fold (solana_litesvm) on a full Serum life:
/// Serum has no instruction that closes a market, so the market is never
/// Gone, the fold writes nothing, and the resurrection rule stays open —
/// Undecidable, not Pass.
#[test]
fn close_resurrection_never_arises_on_serum() {
    let mut world = World::new(380);
    let trader = world.trader();
    world.without_sigverify();
    let txs = vec![
        init_tx(&mut world, 100, 10),
        {
            let a = world.new_order_accounts(&trader);
            world.tx(new_order_bid(1), a, &[&trader.owner])
        },
        world.disable_tx(Address::from_str_const(DISABLE_AUTHORITY)),
    ];
    let t = trace(&mut world, txs);
    assert_eq!(accepted(&t), [true, true, true]);
    let key = close_resurrection_ns().key(RESURRECTED_AFTER_CLOSE);
    assert!(!t.summary.values.contains_key(&key));
    let rule = Schema {
        name: "no resurrection".into(),
        width: None,
        fields: vec![path_field(&key, vec![one_of(&["false"])])],
        rewrites: vec![],
        rest: None,
    };
    let report = eval_schema(&rule, &t.summary, None);
    assert!(report.ok());
    assert_eq!(undecided(&report), [key]);
}

// ------------------------------------------------------ (d) after a close

fn ghost<'a>(summary: &'a ValueCtx, member: &str) -> Option<&'a AbsVal> {
    summary.values.get(&after_close_ns().key(member))
}

/// Region-2 finding. The listing says deprecated from step 2 on; the program
/// cannot see the listing and takes a **new order** there (it moves
/// `pc_deposits_total`, byte 197). `moved_after_close = true`: the law
/// "no state transition after a close marker" fails. The exit stays open.
#[test]
fn elf_takes_new_orders_after_the_listing_says_deprecated() {
    let mut world = World::new(380);
    let trader = world.trader();
    let order = |w: &mut World, id| {
        let a = w.new_order_accounts(&trader);
        w.tx(new_order_bid(id), a, &[&trader.owner])
    };
    let txs = vec![
        init_tx(&mut world, 100, 10),
        order(&mut world, 1),
        order(&mut world, 2),
        {
            let a = world.settle_accounts(&trader);
            world.tx(SETTLE_FUNDS.to_vec(), a, &[&trader.owner])
        },
    ];
    let t = trace(&mut world, txs);
    assert_eq!(accepted(&t), [true, true, true, true]);
    let (pre, post) = (part(&t.steps[2], "pre"), part(&t.steps[2], "post"));
    assert_ne!(
        pre.values.get("pc_deposits_total"),
        post.values.get("pc_deposits_total"),
        "the order after the marker moved the market"
    );

    // The deprecated step's photo with the listing: protocol green, policy red.
    let post = part(&t.steps[2], "post")
        .put("address", tiny_ir::Fact::Lit(world.market.to_string()))
        .put("owner_program", tiny_ir::Fact::Lit(SERUM_DEX_V1.into()));
    let photo = listed_market(listing_photo("X/Y", true, SERUM_DEX_V1), post);
    assert_eq!(
        fail_fields(
            "policy",
            &eval_schema(&deprecated_policy_schema(), &photo, None)
        ),
        ["market.account_flags"]
    );

    let summary = after_close_fold(&t, Marker::ListedFrom(2));
    assert_eq!(
        ghost(&summary, MOVED_AFTER_CLOSE),
        Some(&AbsVal::known("true"))
    );
    assert_eq!(
        ghost(&summary, EXIT_REFUSED_AFTER_CLOSE),
        Some(&AbsVal::known("false"))
    );
    assert_eq!(
        fail_fields(
            "no-move",
            &eval_schema(&no_move_after_close_schema(), &summary, None)
        ),
        [after_close_ns().key(MOVED_AFTER_CLOSE)]
    );
    assert!(eval_schema(&exit_open_after_close_schema(), &summary, None).ok());
}

/// The on-chain marker. The authority's real `DisableMarket` sets flags 131;
/// afterwards the ELF refuses **everything** with `Custom(0)` (the market
/// no longer loads): no new order — region-1, `moved_after_close = false` —
/// but also no cancel and no settle: the trader's 11 native pc units stay
/// locked in its OpenOrders. `exit_refused_after_close = true`: the exit law
/// fails. serum_demo's schema still calls 131 legal state: legal, and terminal.
#[test]
fn elf_disable_closes_the_market_and_its_exits() {
    let mut world = World::new(380);
    let trader = world.trader();
    world.without_sigverify();
    let txs = vec![
        init_tx(&mut world, 100, 10),
        {
            let a = world.new_order_accounts(&trader);
            world.tx(new_order_bid(1), a, &[&trader.owner])
        },
        world.disable_tx(Address::from_str_const(DISABLE_AUTHORITY)),
        {
            let a = world.new_order_accounts(&trader);
            world.tx(new_order_bid(2), a, &[&trader.owner])
        },
        {
            let a = world.cancel_accounts(&trader);
            world.tx(cancel_by_client_id(1), a, &[&trader.owner])
        },
        {
            let a = world.settle_accounts(&trader);
            world.tx(SETTLE_FUNDS.to_vec(), a, &[&trader.owner])
        },
    ];
    let t = trace(&mut world, txs);
    assert_eq!(accepted(&t), [true, true, true, false, false, false]);

    let summary = after_close_fold(&t, Marker::Disabled);
    assert_eq!(
        ghost(&summary, MOVED_AFTER_CLOSE),
        Some(&AbsVal::known("false"))
    );
    assert_eq!(
        ghost(&summary, EXIT_REFUSED_AFTER_CLOSE),
        Some(&AbsVal::known("true"))
    );
    assert!(eval_schema(&no_move_after_close_schema(), &summary, None).ok());
    assert_eq!(
        fail_fields(
            "exit",
            &eval_schema(&exit_open_after_close_schema(), &summary, None)
        ),
        [after_close_ns().key(EXIT_REFUSED_AFTER_CLOSE)]
    );

    // The disabled market is legal under serum_demo's schema ({3, 131}).
    let post = part(&t.steps[2], "post")
        .put("address", tiny_ir::Fact::Lit(world.market.to_string()))
        .put("owner_program", tiny_ir::Fact::Lit(SERUM_DEX_V1.into()));
    assert!(eval_schema(&market_schema().0, &post, None).ok());

    // The refusals, by code; the funds, where they stay.
    let exits = [
        (SETTLE_FUNDS.to_vec(), world.settle_accounts(&trader)),
        (cancel_by_client_id(1), world.cancel_accounts(&trader)),
    ];
    for (data, accounts) in exits {
        let (err, _) = send(&mut world.svm, data, accounts, &[&trader.owner]).expect_err("refused");
        assert_eq!(
            err,
            TransactionError::InstructionError(0, InstructionError::Custom(0))
        );
    }
    let oo = world.data(&trader.open_orders);
    let pc_total = u64::from_le_bytes(oo[101..109].try_into().expect("8 bytes"));
    assert_eq!(pc_total, 11, "the bid's pc is still held for the trader");
}

/// The marker never reached → the fold writes nothing → both rules open.
#[test]
fn no_marker_leaves_the_after_close_laws_open() {
    let mut world = World::new(380);
    let txs = vec![init_tx(&mut world, 100, 10)];
    let t = trace(&mut world, txs);
    let summary = after_close_fold(&t, Marker::Disabled);
    assert!(summary.values.is_empty());
    for schema in [no_move_after_close_schema(), exit_open_after_close_schema()] {
        let report = eval_schema(&schema, &summary, None);
        assert!(report.ok());
        assert_eq!(undecided(&report).len(), 1);
    }
}
