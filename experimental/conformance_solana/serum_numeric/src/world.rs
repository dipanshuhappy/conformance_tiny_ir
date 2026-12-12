//! The real 2020 Serum DEX v1 ELF, run under LiteSVM: one market, its
//! queues and book, two traders. This is the **subject's** execution — it
//! produces bytes; it never decides a verdict.
//!
//! Encodings and account lists are serum-dex's initial release (`276b2c6`,
//! `dex/src/instruction.rs` and `state.rs` account parsers), the release
//! `solana_litesvm/tests/serum_loader_experiment.rs` showed this ELF accepts.

use litesvm::LiteSVM;
use serum_demo::{create_program_address, MARKET_LEN};
use solana_account::Account;
use solana_address::Address;
use solana_instruction::error::InstructionError;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_signer::Signer;
use solana_transaction::Transaction;
use solana_transaction_error::TransactionError;

use crate::camera::Snapshot;

/// The program account's data on mainnet, fetched 2026-12-06
/// (`solana_litesvm/fixtures/serum_dex_v1.so`, sha256 `00ce8e35…ecbc0`;
/// byte-identical to `/tmp/dex_v3.so`). Reused by path, not copied.
pub const ELF: &[u8] = include_bytes!("../../solana_litesvm/fixtures/serum_dex_v1.so");
pub const PROGRAM: Address =
    Address::from_str_const("4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn");
pub const TOKEN: Address = Address::from_str_const("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
const RENT_SYSVAR: Address = Address::from_str_const("SysvarRent111111111111111111111111111111111");

/// `OpenOrders` v1: 5 + 3208 + 7 bytes.
pub const OPEN_ORDERS_LEN: usize = 3220;
/// The event queue as the loader experiment seats it.
pub const EVENT_Q_LEN: usize = 262_144 + 12;

/// Market parameters, as `InitializeMarketInstruction` takes them.
#[derive(Debug, Clone, Copy)]
pub struct Params {
    pub coin_lot_size: u64,
    pub pc_lot_size: u64,
    /// `u16` on the wire; stored as a `u64` word in `MarketState`.
    pub fee_rate_bps: u16,
    pub pc_dust_threshold: u64,
}

/// `Side` on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Bid = 0,
    Ask = 1,
}

/// One trader: a keypair, an open-orders account, and a wallet per side.
#[derive(Debug)]
pub struct Trader {
    pub owner: Keypair,
    pub open_orders: Address,
    pub coin_wallet: Address,
    pub pc_wallet: Address,
}

/// What a transaction did: its logs, or the error and logs.
pub type Outcome = Result<Vec<String>, (TransactionError, Vec<String>)>;

/// A real initialized market on the real ELF.
pub struct World {
    pub svm: LiteSVM,
    pub market: Address,
    pub req_q: Address,
    pub event_q: Address,
    pub bids: Address,
    pub asks: Address,
    pub coin_vault: Address,
    pub pc_vault: Address,
    pub coin_mint: Address,
    pub pc_mint: Address,
    pub vault_signer: Address,
    pub payer: Keypair,
    /// Every open-orders account this world seated: the whole-ledger
    /// camera's enumeration (what `getProgramAccounts` is on a cluster).
    pub all_open_orders: Vec<Address>,
}

/// One instruction, photographed around: the whole ledger before and
/// after, and whether the program accepted it.
#[derive(Debug, Clone)]
pub struct Step {
    pub label: String,
    pub pre: Snapshot,
    pub post: Snapshot,
    pub ok: bool,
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

fn mint_bytes() -> Vec<u8> {
    let mut d = vec![0u8; 82];
    d[44] = 6; // decimals
    d[45] = 1; // is_initialized
    d
}

/// An initialized SPL token account holding `amount`, no delegate, no
/// close authority.
pub fn token_account_bytes(mint: &Address, owner: &[u8; 32], amount: u64) -> Vec<u8> {
    let mut d = vec![0u8; 165];
    d[0..32].copy_from_slice(mint.as_ref());
    d[32..64].copy_from_slice(owner);
    d[64..72].copy_from_slice(&amount.to_le_bytes());
    d[108] = 1;
    d
}

/// `[u64; 4]` as the ELF compares pubkeys (`to_aligned_bytes`): four
/// little-endian words. `ConsumeEvents` binary-searches open-orders
/// accounts in this order.
fn aligned(key: &Address) -> [u64; 4] {
    let b = key.to_bytes();
    std::array::from_fn(|i| u64::from_le_bytes(b[i * 8..i * 8 + 8].try_into().expect("8")))
}

impl World {
    /// Seat the program as mainnet holds it, zeroed dex accounts, two
    /// mints, two vaults owned by the vault signer; run `InitializeMarket`.
    pub fn new(params: Params) -> World {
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
        let payer = Keypair::new();
        svm.airdrop(&payer.pubkey(), 100_000_000_000)
            .expect("airdrop");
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
        seat(&mut svm, event_q, PROGRAM, vec![0; EVENT_Q_LEN]);
        seat(&mut svm, bids, PROGRAM, vec![0; 65_536 + 12]);
        seat(&mut svm, asks, PROGRAM, vec![0; 65_536 + 12]);
        seat(&mut svm, coin_mint, TOKEN, mint_bytes());
        seat(&mut svm, pc_mint, TOKEN, mint_bytes());
        seat(
            &mut svm,
            coin_vault,
            TOKEN,
            token_account_bytes(&coin_mint, &signer, 0),
        );
        seat(
            &mut svm,
            pc_vault,
            TOKEN,
            token_account_bytes(&pc_mint, &signer, 0),
        );
        let mut world = World {
            svm,
            market,
            req_q,
            event_q,
            bids,
            asks,
            coin_vault,
            pc_vault,
            coin_mint,
            pc_mint,
            vault_signer: Address::new_from_array(signer),
            payer,
            all_open_orders: vec![],
        };
        let mut data = vec![0, 0, 0, 0, 0];
        data.extend(params.coin_lot_size.to_le_bytes());
        data.extend(params.pc_lot_size.to_le_bytes());
        data.extend(params.fee_rate_bps.to_le_bytes());
        data.extend(nonce.to_le_bytes());
        data.extend(params.pc_dust_threshold.to_le_bytes());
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
        world
            .send(data, accounts, &[])
            .expect("InitializeMarket on the real ELF");
        world
    }

    /// One instruction to the program, signed by the payer and `signers`.
    pub fn send(
        &mut self,
        data: Vec<u8>,
        accounts: Vec<AccountMeta>,
        signers: &[&Keypair],
    ) -> Outcome {
        let ix = Instruction {
            program_id: PROGRAM,
            accounts,
            data,
        };
        let mut all: Vec<&Keypair> = vec![&self.payer];
        all.extend_from_slice(signers);
        self.svm.expire_blockhash();
        let tx = Transaction::new_signed_with_payer(
            &[ix],
            Some(&self.payer.pubkey()),
            &all,
            self.svm.latest_blockhash(),
        );
        self.svm
            .send_transaction(tx)
            .map(|meta| meta.logs)
            .map_err(|f| (f.err, f.meta.logs))
    }

    /// A trader with a zeroed open-orders account and funded wallets.
    pub fn trader(&mut self, coin: u64, pc: u64) -> Trader {
        let owner = Keypair::new();
        let [open_orders, coin_wallet, pc_wallet] = std::array::from_fn(|_| Address::new_unique());
        let key = owner.pubkey().to_bytes();
        seat(
            &mut self.svm,
            open_orders,
            PROGRAM,
            vec![0; OPEN_ORDERS_LEN],
        );
        self.all_open_orders.push(open_orders);
        seat(
            &mut self.svm,
            coin_wallet,
            TOKEN,
            token_account_bytes(&self.coin_mint, &key, coin),
        );
        seat(
            &mut self.svm,
            pc_wallet,
            TOKEN,
            token_account_bytes(&self.pc_mint, &key, pc),
        );
        Trader {
            owner,
            open_orders,
            coin_wallet,
            pc_wallet,
        }
    }

    /// `NewOrder` (tag 1): side u32, limit_price u64 (pc lots per coin
    /// lot), max_qty u64 (coin lots), order_type u32 (0 = Limit), client_id.
    pub fn new_order(&mut self, t: &Trader, side: Side, price: u64, qty: u64) -> Outcome {
        let mut data = vec![0, 1, 0, 0, 0];
        data.extend((side as u32).to_le_bytes());
        data.extend(price.to_le_bytes());
        data.extend(qty.to_le_bytes());
        data.extend(0u32.to_le_bytes());
        data.extend(0u64.to_le_bytes());
        let payer = match side {
            Side::Bid => t.pc_wallet,
            Side::Ask => t.coin_wallet,
        };
        let accounts = vec![
            AccountMeta::new(self.market, false),
            AccountMeta::new(t.open_orders, false),
            AccountMeta::new(self.req_q, false),
            AccountMeta::new(payer, false),
            AccountMeta::new_readonly(t.owner.pubkey(), true),
            AccountMeta::new(self.coin_vault, false),
            AccountMeta::new(self.pc_vault, false),
            AccountMeta::new_readonly(TOKEN, false),
            AccountMeta::new_readonly(RENT_SYSVAR, false),
        ];
        let owner = t.owner.insecure_clone();
        self.send(data, accounts, &[&owner])
    }

    /// `MatchOrders` (tag 2): u16 limit. The two fee receivables are
    /// listed and unused by this release.
    pub fn match_orders(&mut self, limit: u16) -> Outcome {
        let mut data = vec![0, 2, 0, 0, 0];
        data.extend(limit.to_le_bytes());
        let accounts = vec![
            AccountMeta::new(self.market, false),
            AccountMeta::new(self.req_q, false),
            AccountMeta::new(self.event_q, false),
            AccountMeta::new(self.bids, false),
            AccountMeta::new(self.asks, false),
            AccountMeta::new(self.coin_vault, false),
            AccountMeta::new(self.pc_vault, false),
        ];
        self.send(data, accounts, &[])
    }

    /// `ConsumeEvents` (tag 3): open-orders accounts in the ELF's order,
    /// then market, event queue, and two unused fee receivables.
    pub fn consume_events(&mut self, traders: &[&Trader], limit: u16) -> Outcome {
        let mut data = vec![0, 3, 0, 0, 0];
        data.extend(limit.to_le_bytes());
        let mut oo: Vec<Address> = traders.iter().map(|t| t.open_orders).collect();
        oo.sort_by_key(aligned);
        let mut accounts: Vec<AccountMeta> =
            oo.into_iter().map(|k| AccountMeta::new(k, false)).collect();
        accounts.extend([
            AccountMeta::new(self.market, false),
            AccountMeta::new(self.event_q, false),
            AccountMeta::new(self.coin_vault, false),
            AccountMeta::new(self.pc_vault, false),
        ]);
        self.send(data, accounts, &[])
    }

    /// `SettleFunds` (tag 5): free balances back to the trader's wallets.
    pub fn settle(&mut self, t: &Trader) -> Outcome {
        let accounts = vec![
            AccountMeta::new(self.market, false),
            AccountMeta::new(t.open_orders, false),
            AccountMeta::new_readonly(t.owner.pubkey(), true),
            AccountMeta::new(self.coin_vault, false),
            AccountMeta::new(self.pc_vault, false),
            AccountMeta::new(t.coin_wallet, false),
            AccountMeta::new(t.pc_wallet, false),
            AccountMeta::new_readonly(self.vault_signer, false),
            AccountMeta::new_readonly(TOKEN, false),
        ];
        let owner = t.owner.insecure_clone();
        self.send(vec![0, 5, 0, 0, 0], accounts, &[&owner])
    }

    /// The account's data, as the ledger holds it now.
    pub fn data(&self, key: &Address) -> Vec<u8> {
        self.svm.get_account(key).expect("account").data
    }

    /// The whole ledger now: market, vaults, event queue, and **every**
    /// open-orders account.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            all_open_orders: true,
            ..self.op_snapshot(&self.all_open_orders.clone())
        }
    }

    /// What one instruction's account list shows: the same market
    /// accounts, and only the open-orders accounts it names.
    pub fn op_snapshot(&self, named: &[Address]) -> Snapshot {
        Snapshot {
            market: self.data(&self.market),
            coin_vault: self.data(&self.coin_vault),
            pc_vault: self.data(&self.pc_vault),
            event_q: self.data(&self.event_q),
            open_orders: named.iter().map(|k| self.data(k)).collect(),
            all_open_orders: false,
        }
    }

    /// Run one instruction and photograph the whole ledger around it.
    pub fn step(&mut self, label: &str, run: impl FnOnce(&mut World) -> Outcome) -> Step {
        let pre = self.snapshot();
        let outcome = run(self);
        if let Err((err, logs)) = &outcome {
            eprintln!("[{label}] refused: {err:?} {logs:?}");
        }
        Step {
            label: label.into(),
            pre,
            post: self.snapshot(),
            ok: outcome.is_ok(),
        }
    }
}

/// The program's own refusal, as a custom error code or another
/// instruction error.
pub fn instruction_error(outcome: &Outcome) -> Option<&InstructionError> {
    match outcome {
        Err((TransactionError::InstructionError(0, e), _)) => Some(e),
        _ => None,
    }
}
