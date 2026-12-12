//! Seam (b): deprecated-not-disabled, on live data. The listing (serum-ts
//! `MARKETS`, `fixtures/serum_ts_markets.json`) writes `deprecated: true`;
//! the program's only close marker is the Disabled bit. Joined into one
//! photo, the policy law `deprecated ⇒ Disabled` fails on every listed
//! deprecated market while each passes its protocol schema.

use serum_demo::SERUM_DEX_V1;
use serum_lifecycle::world::{send, World, DISABLE_MARKET};
use serum_lifecycle::{
    deprecated_policy_schema, listed_market, listing_photo, mainnet_markets, observe,
    protocol_schema, v1_schema, DISABLE_AUTHORITY,
};
use solana_address::Address;
use solana_instruction::error::InstructionError;
use solana_instruction::AccountMeta;
use solana_keypair::Keypair;
use solana_observe::AccountEnvelope;
use solana_signer::Signer;
use solana_transaction_error::TransactionError;
use tiny_ir::{eval_schema, FindingKind, ValueCtx};

fn fail_fields(report: &tiny_ir::CheckReport) -> Vec<String> {
    report.fails().map(|f| f.field.clone()).collect()
}

/// The live gap. 53 listed-deprecated markets on three programs: every one
/// passes its protocol schema, and every one fails the policy law at
/// `market.account_flags` (it reads 3: Initialized | Market) — and only
/// there; the listing names the right owner for all 53.
#[test]
fn every_listed_deprecated_market_passes_protocol_and_fails_policy() {
    let listed: Vec<_> = mainnet_markets()
        .into_iter()
        .filter(|f| f.listed())
        .collect();
    assert_eq!(listed.len(), 53);
    let mut per_program = std::collections::BTreeMap::<String, usize>::new();
    for f in &listed {
        let schema = protocol_schema(&f.owner, f.data.len()).expect("schema");
        let market = f.photo(&schema);
        assert!(eval_schema(&schema.0, &market, None).ok(), "{}", f.pubkey);

        let photo = listed_market(listing_photo(&f.name, true, &f.listed_program), market);
        let report = eval_schema(&deprecated_policy_schema(), &photo, None);
        assert_eq!(
            fail_fields(&report),
            ["market.account_flags"],
            "{} {}",
            f.name,
            f.pubkey
        );
        assert_eq!(report.findings.len(), 1, "{}", report.undecided_summary());
        *per_program.entry(f.owner.clone()).or_default() += 1;
    }
    eprintln!(
        "deprecated ∧ ¬Disabled, slot {}: {per_program:?}",
        listed[0].slot
    );
    assert_eq!(per_program.values().sum::<usize>(), 53);
}

/// An unlisted market (CTXjuu…): no listing part, so the `when` cannot be
/// read and the owner comparison has one side unobserved. Both Undecidable —
/// not listed is not "not deprecated".
#[test]
fn an_unlisted_market_leaves_the_policy_open() {
    let f = serum_lifecycle::fixture("CTXjuuqLXdddQyzBr1NwBbt3yJMeyn2FxMEZbvSfVohe");
    let schema = protocol_schema(&f.owner, f.data.len()).expect("schema");
    let photo = tiny_ir::joined([("market", f.photo(&schema))]).expect("one name");
    let report = eval_schema(&deprecated_policy_schema(), &photo, None);
    assert!(report.ok(), "{}", report.fail_summary());
    let open: Vec<_> = report
        .findings
        .iter()
        .filter(|x| x.kind == FindingKind::Undecidable)
        .map(|x| x.field.as_str())
        .collect();
    assert_eq!(open, ["market.account_flags", "listing.program_id"]);
}

/// The law is conditional: a listing that does not say deprecated does not
/// bind the flags (real BTC/USDT bytes, listing planted as `false`).
#[test]
fn a_live_listing_does_not_bind_the_flags() {
    let f = serum_lifecycle::fixture("8AcVjMG2LTbpkjNoyq8RwysokqZunkjy3d5JDzxC6BJa");
    let schema = v1_schema(&[SERUM_DEX_V1]);
    let photo = listed_market(
        listing_photo(&f.name, false, &f.listed_program),
        f.photo(&schema),
    );
    let report = eval_schema(&deprecated_policy_schema(), &photo, None);
    assert!(report.ok(), "{}", report.fail_summary());
    assert_eq!(report.findings.len(), 0);
}

/// A listing that names the wrong program fails the owner comparison.
#[test]
fn a_listing_with_the_wrong_program_fails() {
    let f = serum_lifecycle::fixture("8AcVjMG2LTbpkjNoyq8RwysokqZunkjy3d5JDzxC6BJa");
    let schema = v1_schema(&[SERUM_DEX_V1]);
    let photo = listed_market(
        listing_photo(&f.name, true, serum_lifecycle::SERUM_DEX_V2),
        f.photo(&schema),
    );
    let report = eval_schema(&deprecated_policy_schema(), &photo, None);
    assert_eq!(
        fail_fields(&report),
        ["market.account_flags", "listing.program_id"]
    );
}

fn world_photo(world: &World) -> ValueCtx {
    let a = world.svm.get_account(&world.market).expect("market");
    let schema = v1_schema(&[SERUM_DEX_V1]);
    let env = AccountEnvelope {
        owner: a.owner.to_bytes(),
        lamports: a.lamports,
        executable: a.executable,
        rent_epoch: Some(a.rent_epoch),
        data: a.data,
    };
    observe(&schema.0, &schema.1, &env, &world.market.to_string())
}

fn policy_on(world: &World) -> tiny_ir::CheckReport {
    let photo = listed_market(listing_photo("X/Y", true, SERUM_DEX_V1), world_photo(world));
    eval_schema(&deprecated_policy_schema(), &photo, None)
}

/// Region-1: `DisableMarket` is gated. A stranger who signs is refused
/// (`Custom(53)`); the flags stay 3 and the policy still fails.
#[test]
fn elf_refuses_disable_by_a_stranger() {
    let mut world = World::new(380);
    world.init().expect("init");
    let stranger = Keypair::new();
    let accounts = vec![
        AccountMeta::new(world.market, false),
        AccountMeta::new_readonly(stranger.pubkey(), true),
    ];
    let (err, _) = send(
        &mut world.svm,
        DISABLE_MARKET.to_vec(),
        accounts,
        &[&stranger],
    )
    .expect_err("not the authority");
    assert_eq!(
        err,
        TransactionError::InstructionError(0, InstructionError::Custom(53))
    );
    assert_eq!(fail_fields(&policy_on(&world)), ["market.account_flags"]);
}

/// The policy **can** go green: the authority hard-coded in the ELF disables
/// the market, the real ELF writes flags 131, and the policy passes. The
/// transaction names the authority as signer without its key; the SVM runs
/// with sigverify off (the program still checks `is_signer` and the key).
#[test]
fn elf_disable_by_the_authority_makes_the_policy_pass() {
    let mut world = World::new(380);
    world.init().expect("init");
    assert_eq!(fail_fields(&policy_on(&world)), ["market.account_flags"]);
    world.without_sigverify();
    let tx = world.disable_tx(Address::from_str_const(DISABLE_AUTHORITY));
    world
        .svm
        .send_transaction(tx)
        .expect("DisableMarket by the authority");
    assert_eq!(world.data(&world.market)[5], 131);
    let report = policy_on(&world);
    assert!(report.ok(), "{}", report.fail_summary());
    assert_eq!(report.findings.len(), 0);
}
