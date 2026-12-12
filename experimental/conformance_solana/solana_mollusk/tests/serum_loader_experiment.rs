//! Experiment, level 1: does Mollusk load and invoke the **real** 2020 Serum
//! DEX v1 ELF (`4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn`, owned on
//! mainnet by `BPFLoader1111111111111111111111111111111111`, the deprecated
//! loader with unaligned input serialization)?
//!
//! The test asserts what was **observed**, not what is hoped. Level 2 (a
//! real `InitializeMarket`, judged pre / post) lives in the LiteSVM
//! workspace: `solana_litesvm/tests/serum_loader_experiment.rs`.

use mollusk_svm::program::loader_keys::LOADER_V1;
use mollusk_svm::Mollusk;
use solana_account::Account;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;

/// The program account's data on mainnet, shared with the LiteSVM
/// experiment (one copy of the 231288 bytes; see that file for the fetch).
const ELF: &[u8] = include_bytes!("../../solana_litesvm/fixtures/serum_dex_v1.so");
const PROGRAM: Pubkey = Pubkey::from_str_const("4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn");

fn mollusk() -> Mollusk {
    let mut mollusk = Mollusk::default();
    // Panics ("Failed to load program ELF …") if the loader or verifier refuses.
    mollusk.add_program_with_loader_and_elf(&PROGRAM, &LOADER_V1, ELF);
    mollusk
}

/// `(raw_result as Debug, compute units)`. The error type is
/// `solana_instruction_error::InstructionError`, which this crate does not
/// depend on (and `solana_instruction` 4 does not re-export); its `Debug`
/// form names the variant exactly.
fn invoke(data: Vec<u8>) -> (String, u64) {
    let ix = Instruction {
        program_id: PROGRAM,
        accounts: vec![],
        data,
    };
    let no_accounts: &[(Pubkey, Account)] = &[];
    let result = mollusk().process_instruction(&ix, no_accounts);
    (
        format!("{:?}", result.raw_result),
        result.compute_units_consumed,
    )
}

/// Level 1, observed: the deprecated-loader ELF loads into Mollusk's program
/// cache and runs. Empty data fails `MarketInstruction::unpack`, which serum
/// maps to `ProgramError::InvalidArgument` — the program's own answer, after
/// it consumed compute units.
#[test]
fn level1_deprecated_loader_elf_runs() {
    let (result, units) = invoke(vec![]);
    eprintln!("mollusk: {result} after {units} CU");
    assert_eq!(result, "Err(InvalidArgument)");
    assert!(units > 0, "the code ran: {units} CU");
}

/// A wrong version byte: still the program's refusal, not the loader's.
#[test]
fn level1_wrong_version_is_the_programs_refusal() {
    let (result, units) = invoke(vec![9; 5]);
    eprintln!("mollusk: {result} after {units} CU");
    assert_eq!(result, "Err(InvalidArgument)");
    assert!(units > 0, "the code ran: {units} CU");
}

/// What pins the **deprecated** loader: with no accounts, the aligned and
/// unaligned input layouts are byte-identical, so the two tests above would
/// pass under any loader. With accounts they differ. A real
/// `InitializeMarket` (initial-release encoding: 9 accounts, no rent sysvar)
/// succeeds only if Mollusk hands the ELF the unaligned layout it was
/// built for. Observed: it succeeds, and the market reads `serum`,
/// flags 3, its own address.
#[test]
fn deprecated_serialization_runs_initialize_market() {
    let token = Pubkey::from_str_const("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
    let market = Pubkey::new_unique();
    let (nonce, signer) = (0u64..)
        .find_map(|n| {
            Pubkey::create_program_address(&[market.as_ref(), &n.to_le_bytes()], &PROGRAM)
                .ok()
                .map(|k| (n, k))
        })
        .expect("some nonce lands off the curve");
    let account = |owner: Pubkey, data: Vec<u8>| Account {
        lamports: 1_000_000_000,
        data,
        owner,
        executable: false,
        rent_epoch: 0,
    };
    let mint = || {
        let mut d = vec![0u8; 82];
        d[45] = 1;
        d
    };
    let vault = |mint: &Pubkey| {
        let mut d = vec![0u8; 165];
        d[0..32].copy_from_slice(mint.as_ref());
        d[32..64].copy_from_slice(signer.as_ref());
        d[108] = 1;
        d
    };
    let [req_q, event_q, bids, asks, coin_vault, pc_vault, coin_mint, pc_mint] =
        std::array::from_fn(|_| Pubkey::new_unique());
    let accounts = vec![
        (market, account(PROGRAM, vec![0; 380])),
        (req_q, account(PROGRAM, vec![0; 5120 + 12])),
        (event_q, account(PROGRAM, vec![0; 262_144 + 12])),
        (bids, account(PROGRAM, vec![0; 65_536 + 12])),
        (asks, account(PROGRAM, vec![0; 65_536 + 12])),
        (coin_vault, account(token, vault(&coin_mint))),
        (pc_vault, account(token, vault(&pc_mint))),
        (coin_mint, account(token, mint())),
        (pc_mint, account(token, mint())),
    ];
    let metas = accounts
        .iter()
        .enumerate()
        .map(|(i, (key, _))| match i {
            0..=6 => solana_instruction::AccountMeta::new(*key, false),
            _ => solana_instruction::AccountMeta::new_readonly(*key, false),
        })
        .collect();
    let mut data = vec![0u8, 0, 0, 0, 0];
    data.extend(100u64.to_le_bytes());
    data.extend(10u64.to_le_bytes());
    data.extend(0u16.to_le_bytes());
    data.extend(nonce.to_le_bytes());
    data.extend(100u64.to_le_bytes());
    let ix = Instruction {
        program_id: PROGRAM,
        accounts: metas,
        data,
    };
    let result = mollusk().process_instruction(&ix, &accounts);
    assert_eq!(format!("{:?}", result.raw_result), "Ok(())");
    let post = &result.resulting_accounts[0].1.data;
    assert_eq!(&post[..5], b"serum");
    assert_eq!(post[5..13], 3u64.to_le_bytes());
    assert_eq!(&post[13..45], market.as_ref());
}
