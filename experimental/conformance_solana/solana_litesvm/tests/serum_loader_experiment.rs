//! Experiment: can LiteSVM load and run the **real** 2020 Serum DEX v1 ELF
//! (`4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn`, 231288 bytes, owner
//! `BPFLoader1111111111111111111111111111111111`, built with rust-bpf v0.12 /
//! solana-sdk 1.3.4)? Each test asserts what was **observed**; a test is a
//! fact, not a hope.
//!
//! - Level 1 — the SVM loads and invokes the ELF. A program error counts:
//!   the code ran. A loader / verifier refusal would not. **Observed: yes**,
//!   by both `add_program_with_loader(.., bpf_loader_deprecated)` and a
//!   program account seated exactly as mainnet holds it.
//! - Level 2 — a real `InitializeMarket` (encoding and account list from
//!   serum-dex's initial release, commit `276b2c6`: 9 accounts, no rent
//!   sysvar). **Observed: yes.** The pre / post market is photographed by
//!   `serum_demo`'s schema and the transition is judged as one photo.

use litesvm::LiteSVM;
use serum_demo::{
    create_program_address, market_and_vaults, market_schema, market_vaults_schema, observe_market,
    MARKET_LEN,
};
use solana_account::Account;
use solana_address::Address;
use solana_instruction::error::InstructionError;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_observe::spl::spl_token_account_schema;
use solana_observe::{observe_envelope, path_field, AccountEnvelope};
use solana_signer::Signer;
use solana_transaction::Transaction;
use solana_transaction_error::TransactionError;
use tiny_ir::{eq_field, eval_schema, joined, one_of, CheckReport, Schema, ValueCtx};

/// The program account's data on mainnet (`fixtures/serum_dex_v1.so`,
/// sha256 `00ce8e35…ecbc0`), fetched 2026-12-06.
const ELF: &[u8] = include_bytes!("../fixtures/serum_dex_v1.so");
const PROGRAM: Address = Address::from_str_const("4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn");
const TOKEN: Address = Address::from_str_const("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
/// `MarketInstruction::InitializeMarket`: version byte 0, then bincode's
/// u32 LE variant tag 0.
const INITIALIZE_MARKET: [u8; 5] = [0, 0, 0, 0, 0];

type Outcome = Result<Vec<String>, (TransactionError, Vec<String>)>;

fn send(svm: &mut LiteSVM, data: Vec<u8>, accounts: Vec<AccountMeta>) -> Outcome {
    let payer = Keypair::new();
    svm.airdrop(&payer.pubkey(), 10_000_000_000)
        .expect("airdrop");
    let ix = Instruction {
        program_id: PROGRAM,
        accounts,
        data,
    };
    let tx = Transaction::new_signed_with_payer(
        &[ix],
        Some(&payer.pubkey()),
        &[&payer],
        svm.latest_blockhash(),
    );
    svm.send_transaction(tx)
        .map(|meta| meta.logs)
        .map_err(|f| (f.err, f.meta.logs))
}

/// The program account exactly as mainnet holds it: executable, owned by
/// the deprecated loader, its data the ELF, its lamports mainnet's.
fn mainnet_seat() -> LiteSVM {
    let mut svm = LiteSVM::new();
    svm.set_account(
        PROGRAM,
        Account {
            lamports: 1_610_655_362,
            data: ELF.to_vec(),
            owner: solana_sdk_ids::bpf_loader_deprecated::id(),
            executable: true,
            rent_epoch: u64::MAX,
        },
    )
    .expect("seat the program account");
    svm
}

/// The ELF ran: it consumed compute units and returned a program error.
fn assert_code_ran(outcome: &Outcome) {
    let (err, logs) = outcome.as_ref().expect_err("garbage input is refused");
    assert_eq!(
        *err,
        TransactionError::InstructionError(0, InstructionError::InvalidArgument),
        "{logs:?}"
    );
    assert!(
        logs.iter()
            .any(|l| l.contains("consumed") && !l.contains("consumed 0 of")),
        "the program consumed compute units: {logs:?}"
    );
}

// ---------------------------------------------------------------- level 1

/// LiteSVM's loader-aware API accepts the deprecated loader and the 2020
/// ELF passes its deployment verifier.
#[test]
fn level1_add_program_with_deprecated_loader_loads() {
    let mut svm = LiteSVM::new();
    svm.add_program_with_loader(PROGRAM, ELF, solana_sdk_ids::bpf_loader_deprecated::id())
        .expect("BPFLoader1 is supported");
    // Empty data: `MarketInstruction::unpack` fails, and serum maps that to
    // `ProgramError::InvalidArgument` — a program-level answer.
    assert_code_ran(&send(&mut svm, vec![], vec![]));
}

/// The mainnet seat (no `add_program`, no cache warm-up): the SVM loads
/// the ELF from the account itself, under the deprecated loader, and runs it.
#[test]
fn level1_mainnet_seat_invokes_the_elf() {
    let mut svm = mainnet_seat();
    assert_code_ran(&send(&mut svm, vec![], vec![]));
    // A wrong version byte: still the program's own refusal.
    assert_code_ran(&send(&mut svm, vec![9; 5], vec![]));
}

// ---------------------------------------------------------------- level 2

struct Market {
    svm: LiteSVM,
    market: Address,
    coin_vault: Address,
    pc_vault: Address,
    accounts: Vec<AccountMeta>,
    nonce: u64,
}

fn seat(svm: &mut LiteSVM, key: Address, owner: Address, data: Vec<u8>) {
    let lamports = svm.minimum_balance_for_rent_exemption(data.len());
    svm.set_account(
        key,
        Account {
            lamports,
            data,
            owner,
            executable: false,
            rent_epoch: 0,
        },
    )
    .expect("seat");
}

/// An initialized SPL `Mint` (82 bytes), no authorities.
fn mint_bytes() -> Vec<u8> {
    let mut d = vec![0u8; 82];
    d[44] = 6; // decimals
    d[45] = 1; // is_initialized
    d
}

/// An initialized SPL token account (165 bytes): no delegate, no close
/// authority — serum checks both.
fn vault_bytes(mint: &Address, owner: &[u8; 32]) -> Vec<u8> {
    let mut d = vec![0u8; 165];
    d[0..32].copy_from_slice(mint.as_ref());
    d[32..64].copy_from_slice(owner);
    d[108] = 1;
    d
}

/// Zeroed dex accounts owned by the program (serum-ts sizes: 5 + n + 7,
/// `n % 8 == 0`), two mints, two vaults owned by the vault signer of the
/// first nonce that lands off the curve.
fn market_world() -> Market {
    let mut svm = mainnet_seat();
    let market = Address::new_unique();
    let (nonce, signer) = (0u64..)
        .find_map(|n| {
            create_program_address(&[market.as_ref(), &n.to_le_bytes()], PROGRAM.as_ref())
                .map(|k| (n, k))
        })
        .expect("some nonce lands off the curve");
    let [req_q, event_q, bids, asks, coin_vault, pc_vault, coin_mint, pc_mint] =
        std::array::from_fn(|_| Address::new_unique());
    seat(&mut svm, market, PROGRAM, vec![0; MARKET_LEN]);
    seat(&mut svm, req_q, PROGRAM, vec![0; 5120 + 12]);
    seat(&mut svm, event_q, PROGRAM, vec![0; 262_144 + 12]);
    seat(&mut svm, bids, PROGRAM, vec![0; 65_536 + 12]);
    seat(&mut svm, asks, PROGRAM, vec![0; 65_536 + 12]);
    seat(&mut svm, coin_mint, TOKEN, mint_bytes());
    seat(&mut svm, pc_mint, TOKEN, mint_bytes());
    seat(
        &mut svm,
        coin_vault,
        TOKEN,
        vault_bytes(&coin_mint, &signer),
    );
    seat(&mut svm, pc_vault, TOKEN, vault_bytes(&pc_mint, &signer));
    // Initial release order: market, req_q, event_q, bids, asks, coin_vault,
    // pc_vault, coin_mint, pc_mint. Exactly 9 (`check_assert_eq!(len, 9)`);
    // master's 10th account, the rent sysvar, is refused by this ELF.
    let accounts = vec![
        AccountMeta::new(market, false),
        AccountMeta::new(req_q, false),
        AccountMeta::new(event_q, false),
        AccountMeta::new(bids, false),
        AccountMeta::new(asks, false),
        AccountMeta::new(coin_vault, false),
        AccountMeta::new(pc_vault, false),
        AccountMeta::new_readonly(coin_mint, false),
        AccountMeta::new_readonly(pc_mint, false),
    ];
    Market {
        svm,
        market,
        coin_vault,
        pc_vault,
        accounts,
        nonce,
    }
}

/// `InitializeMarketInstruction` (bincode): coin_lot_size u64,
/// pc_lot_size u64, fee_rate_bps u16, vault_signer_nonce u64,
/// pc_dust_threshold u64 — 34 bytes after the 5-byte header.
fn initialize_market(nonce: u64) -> Vec<u8> {
    let mut data = INITIALIZE_MARKET.to_vec();
    data.extend(100u64.to_le_bytes());
    data.extend(10u64.to_le_bytes());
    data.extend(22u16.to_le_bytes());
    data.extend(nonce.to_le_bytes());
    data.extend(100u64.to_le_bytes());
    data
}

fn envelope(account: &Account) -> AccountEnvelope {
    AccountEnvelope {
        owner: account.owner.to_bytes(),
        lamports: account.lamports,
        executable: account.executable,
        rent_epoch: Some(account.rent_epoch),
        data: account.data.clone(),
    }
}

impl Market {
    fn photo_market(&self) -> ValueCtx {
        let account = self.svm.get_account(&self.market).expect("market");
        observe_market(&envelope(&account), &self.market.to_string())
    }

    fn photo_vault(&self, key: &Address) -> ValueCtx {
        let (schema, codecs) = spl_token_account_schema();
        let account = self.svm.get_account(key).expect("vault");
        observe_envelope(&schema, &codecs, &envelope(&account))
    }
}

/// The InitializeMarket transition, one photo: the market was zeroed
/// (flags 0) and becomes `Initialized | Market` (3), naming itself.
fn initialize_schema() -> Schema {
    Schema {
        name: "serum_dex::InitializeMarket".into(),
        width: None,
        fields: vec![
            path_field("pre.account_flags", vec![one_of(&["0"])]),
            path_field("post.account_flags", vec![one_of(&["3"])]),
            path_field("post.own_address", vec![eq_field("post.address")]),
        ],
        rewrites: vec![],
        rest: None,
    }
}

fn fail_fields(report: &CheckReport) -> Vec<String> {
    for f in report.fails() {
        eprintln!("FAIL {}: {}", f.field, f.message);
    }
    report.fails().map(|f| f.field.clone()).collect()
}

/// The real ELF initializes a market; the photographs agree with every law.
/// The transition passes; the post market passes `market_schema` (tiling
/// included); the vaults' owner equals the ghost the step derives — the
/// program's own `gen_vault_signer_key` check and ours agree.
#[test]
fn level2_initialize_market_is_judged_pre_and_post() {
    let mut world = market_world();
    let pre = world.photo_market();
    let data = initialize_market(world.nonce);
    let logs = send(&mut world.svm, data, world.accounts.clone()).expect("InitializeMarket");
    assert!(
        logs.iter()
            .any(|l| l == "Program log: Initializing market..."),
        "{logs:?}"
    );
    let post = world.photo_market();

    let transition = joined([("pre", pre.clone()), ("post", post.clone())]).expect("two names");
    let report = eval_schema(&initialize_schema(), &transition, None);
    assert!(report.ok(), "{}", report.fail_summary());
    assert_eq!(report.findings.len(), 0, "{}", report.undecided_summary());

    let report = eval_schema(&market_schema().0, &post, None);
    assert!(report.ok(), "{}", report.fail_summary());
    assert_eq!(report.findings.len(), 0, "{}", report.undecided_summary());

    let both = market_and_vaults(
        post,
        world.photo_vault(&world.coin_vault),
        world.photo_vault(&world.pc_vault),
    )
    .expect("three names");
    let report = eval_schema(&market_vaults_schema(), &both, None);
    assert!(report.ok(), "{}", report.fail_summary());
    assert_eq!(report.findings.len(), 0, "{}", report.undecided_summary());

    // The zeroed pre-state is not a market: the padding frame and the
    // flags fail, and so does the self-address law (zeros ≠ address).
    let mut pre_fails = fail_fields(&eval_schema(&market_schema().0, &pre, None));
    pre_fails.dedup();
    assert_eq!(
        pre_fails,
        [
            "head",
            "account_flags",
            "own_address",
            "coin_lot_size",
            "pc_lot_size",
            "tail"
        ]
    );
}

/// Red: the same transition, read backwards (an initialized market
/// "becomes" zeroed), fails on both flags rules and the self-address law.
#[test]
fn level2_backwards_transition_fails() {
    let mut world = market_world();
    let pre = world.photo_market();
    let data = initialize_market(world.nonce);
    send(&mut world.svm, data, world.accounts.clone()).expect("InitializeMarket");
    let post = world.photo_market();
    let backwards = joined([("pre", post), ("post", pre)]).expect("two names");
    let report = eval_schema(&initialize_schema(), &backwards, None);
    assert_eq!(
        fail_fields(&report),
        [
            "pre.account_flags",
            "post.account_flags",
            "post.own_address"
        ]
    );
}

/// A nonce whose signer does not own the vaults: the real program refuses
/// (its `check_assert_eq!(vault_owner, vault_signer)`), the market stays
/// zeroed, and the transition's post rules fail on what really is there.
#[test]
fn level2_wrong_nonce_is_refused_by_the_program() {
    let mut world = market_world();
    let wrong = (world.nonce + 1..)
        .find(|n| {
            create_program_address(&[world.market.as_ref(), &n.to_le_bytes()], PROGRAM.as_ref())
                .is_some()
        })
        .expect("another off-curve nonce");
    let pre = world.photo_market();
    let (err, logs) = send(
        &mut world.svm,
        initialize_market(wrong),
        world.accounts.clone(),
    )
    .expect_err("the vault owner check refuses");
    assert!(
        matches!(
            err,
            TransactionError::InstructionError(0, InstructionError::Custom(_))
        ),
        "{err:?} {logs:?}"
    );
    eprintln!("wrong nonce {wrong}: {err:?}");
    let post = world.photo_market();
    let transition = joined([("pre", pre), ("post", post)]).expect("two names");
    let report = eval_schema(&initialize_schema(), &transition, None);
    assert_eq!(
        fail_fields(&report),
        ["post.account_flags", "post.own_address"]
    );
}
