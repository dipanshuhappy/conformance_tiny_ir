//! The real 2020 ELF in LiteSVM: the program account seated as mainnet
//! holds it, zeroed dex accounts, two mints, two vaults. The recipe is
//! `solana_litesvm/tests/serum_loader_experiment.rs`, with the market's
//! length a parameter (380 is serum-ts V1; 388 is the size of CTXjuu…).

use litesvm::LiteSVM;
use serum_demo::create_program_address;
use solana_account::Account;
use solana_address::Address;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_signer::Signer;
use solana_transaction::Transaction;
use solana_transaction_error::TransactionError;

/// The program account's data on mainnet (sha256 `00ce8e35…ecbc0`, the same
/// bytes as `solana_litesvm/fixtures/serum_dex_v1.so` and `/tmp/dex_v3.so`).
pub const ELF: &[u8] = include_bytes!("../fixtures/serum_dex_v1.so");
pub const PROGRAM: Address =
    Address::from_str_const("4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn");
pub const TOKEN: Address = Address::from_str_const("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");

/// `Ok(logs)` or the refusal with its logs.
pub type Outcome = Result<Vec<String>, (TransactionError, Vec<String>)>;

/// The program account as mainnet holds it: executable, the deprecated
/// loader, the ELF, mainnet's lamports.
pub fn mainnet_seat() -> LiteSVM {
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

/// Seat `data` at `key`, rent-exempt, owned by `owner`.
pub fn seat(svm: &mut LiteSVM, key: Address, owner: Address, data: Vec<u8>) {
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

/// One instruction to the program, signed by a fresh funded payer plus
/// `signers`.
pub fn send(
    svm: &mut LiteSVM,
    data: Vec<u8>,
    accounts: Vec<AccountMeta>,
    signers: &[&Keypair],
) -> Outcome {
    let payer = Keypair::new();
    svm.airdrop(&payer.pubkey(), 10_000_000_000)
        .expect("airdrop");
    svm.expire_blockhash();
    let ix = Instruction {
        program_id: PROGRAM,
        accounts,
        data,
    };
    let mut all: Vec<&Keypair> = vec![&payer];
    all.extend_from_slice(signers);
    let tx = Transaction::new_signed_with_payer(
        &[ix],
        Some(&payer.pubkey()),
        &all,
        svm.latest_blockhash(),
    );
    svm.send_transaction(tx)
        .map(|meta| meta.logs)
        .map_err(|f| (f.err, f.meta.logs))
}

/// An initialized SPL `Mint` (82 bytes), no authorities.
pub fn mint_bytes() -> Vec<u8> {
    let mut d = vec![0u8; 82];
    d[44] = 6;
    d[45] = 1;
    d
}

/// An initialized SPL token account (165 bytes), no delegate.
pub fn vault_bytes(mint: &Address, owner: &[u8; 32], amount: u64) -> Vec<u8> {
    let mut d = vec![0u8; 165];
    d[0..32].copy_from_slice(mint.as_ref());
    d[32..64].copy_from_slice(owner);
    d[64..72].copy_from_slice(&amount.to_le_bytes());
    d[108] = 1;
    d
}

/// `InitializeMarket` (version 0, tag 0): coin_lot u64, pc_lot u64,
/// fee_rate_bps u16, vault_signer_nonce u64, pc_dust_threshold u64.
pub fn initialize_market(coin_lot: u64, pc_lot: u64, nonce: u64) -> Vec<u8> {
    let mut data = vec![0, 0, 0, 0, 0];
    data.extend(coin_lot.to_le_bytes());
    data.extend(pc_lot.to_le_bytes());
    data.extend(22u16.to_le_bytes());
    data.extend(nonce.to_le_bytes());
    data.extend(100u64.to_le_bytes());
    data
}

/// `MatchOrders(limit)`: version 0, tag 2, u16 limit.
pub fn match_orders(limit: u16) -> Vec<u8> {
    let mut data = vec![0, 2, 0, 0, 0];
    data.extend(limit.to_le_bytes());
    data
}

/// `NewOrder` (tag 1): a Limit bid for 1 lot at price 1, `client_id`.
pub fn new_order_bid(client_id: u64) -> Vec<u8> {
    let mut data = vec![0, 1, 0, 0, 0];
    data.extend(0u32.to_le_bytes()); // Side::Bid
    data.extend(1u64.to_le_bytes()); // limit_price
    data.extend(1u64.to_le_bytes()); // max_qty
    data.extend(0u32.to_le_bytes()); // OrderType::Limit
    data.extend(client_id.to_le_bytes());
    data
}

/// `SettleFunds` (tag 5).
pub const SETTLE_FUNDS: [u8; 5] = [0, 5, 0, 0, 0];

/// `CancelOrderByClientId` (tag 6).
pub fn cancel_by_client_id(client_id: u64) -> Vec<u8> {
    let mut data = vec![0, 6, 0, 0, 0];
    data.extend(client_id.to_le_bytes());
    data
}

/// `DisableMarket` (tag 7).
pub const DISABLE_MARKET: [u8; 5] = [0, 7, 0, 0, 0];

/// A user of the market: an OpenOrders account (V1 size, 5 + 3208 + 7) the
/// program initializes on first use, a funded pc wallet, an empty coin wallet.
pub struct Trader {
    pub owner: Keypair,
    pub open_orders: Address,
    pub pc_wallet: Address,
    pub coin_wallet: Address,
}

/// OpenOrders V1: 5 + 3208 + 7.
pub const OPEN_ORDERS_LEN: usize = 3220;

/// A market world on the real ELF.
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
    pub nonce: u64,
    pub signer: [u8; 32],
}

impl World {
    /// Zeroed dex accounts (the market `market_len` bytes), mints, and vaults
    /// owned by the vault signer of the first off-curve nonce.
    pub fn new(market_len: usize) -> World {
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
        seat(&mut svm, market, PROGRAM, vec![0; market_len]);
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
            vault_bytes(&coin_mint, &signer, 0),
        );
        seat(&mut svm, pc_vault, TOKEN, vault_bytes(&pc_mint, &signer, 0));
        World {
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
            nonce,
            signer,
        }
    }

    /// InitializeMarket's 9 accounts (initial-release order, no rent sysvar).
    pub fn init_accounts(&self) -> Vec<AccountMeta> {
        vec![
            AccountMeta::new(self.market, false),
            AccountMeta::new(self.req_q, false),
            AccountMeta::new(self.event_q, false),
            AccountMeta::new(self.bids, false),
            AccountMeta::new(self.asks, false),
            AccountMeta::new(self.coin_vault, false),
            AccountMeta::new(self.pc_vault, false),
            AccountMeta::new_readonly(self.coin_mint, false),
            AccountMeta::new_readonly(self.pc_mint, false),
        ]
    }

    /// MatchOrders' accounts: market, req_q, event_q, bids, asks, and the two
    /// fee receivers (the vaults stand in; with no fills nothing is paid).
    pub fn match_accounts(&self) -> Vec<AccountMeta> {
        vec![
            AccountMeta::new(self.market, false),
            AccountMeta::new(self.req_q, false),
            AccountMeta::new(self.event_q, false),
            AccountMeta::new(self.bids, false),
            AccountMeta::new(self.asks, false),
            AccountMeta::new(self.coin_vault, false),
            AccountMeta::new(self.pc_vault, false),
        ]
    }

    pub fn init(&mut self) -> Outcome {
        let data = initialize_market(100, 10, self.nonce);
        let accounts = self.init_accounts();
        send(&mut self.svm, data, accounts, &[])
    }

    /// `MatchOrders(limit)` on this world's market.
    pub fn match_orders(&mut self, limit: u16) -> Outcome {
        let accounts = self.match_accounts();
        send(&mut self.svm, match_orders(limit), accounts, &[])
    }

    /// A funded trader with a zeroed OpenOrders account.
    pub fn trader(&mut self) -> Trader {
        let owner = Keypair::new();
        self.svm
            .airdrop(&owner.pubkey(), 1_000_000_000)
            .expect("airdrop");
        let key: [u8; 32] = owner.pubkey().to_bytes();
        let [open_orders, pc_wallet, coin_wallet] = std::array::from_fn(|_| Address::new_unique());
        seat(
            &mut self.svm,
            open_orders,
            PROGRAM,
            vec![0; OPEN_ORDERS_LEN],
        );
        seat(
            &mut self.svm,
            pc_wallet,
            TOKEN,
            vault_bytes(&self.pc_mint, &key, 1_000_000),
        );
        seat(
            &mut self.svm,
            coin_wallet,
            TOKEN,
            vault_bytes(&self.coin_mint, &key, 0),
        );
        Trader {
            owner,
            open_orders,
            pc_wallet,
            coin_wallet,
        }
    }

    /// NewOrder's 9 accounts.
    pub fn new_order_accounts(&self, t: &Trader) -> Vec<AccountMeta> {
        vec![
            AccountMeta::new(self.market, false),
            AccountMeta::new(t.open_orders, false),
            AccountMeta::new(self.req_q, false),
            AccountMeta::new(t.pc_wallet, false),
            AccountMeta::new_readonly(t.owner.pubkey(), true),
            AccountMeta::new(self.coin_vault, false),
            AccountMeta::new(self.pc_vault, false),
            AccountMeta::new_readonly(TOKEN, false),
            AccountMeta::new_readonly(solana_sdk_ids::sysvar::rent::id(), false),
        ]
    }

    /// SettleFunds' 9 accounts.
    pub fn settle_accounts(&self, t: &Trader) -> Vec<AccountMeta> {
        vec![
            AccountMeta::new(self.market, false),
            AccountMeta::new(t.open_orders, false),
            AccountMeta::new_readonly(t.owner.pubkey(), true),
            AccountMeta::new(self.coin_vault, false),
            AccountMeta::new(self.pc_vault, false),
            AccountMeta::new(t.coin_wallet, false),
            AccountMeta::new(t.pc_wallet, false),
            AccountMeta::new_readonly(Address::from(self.signer), false),
            AccountMeta::new_readonly(TOKEN, false),
        ]
    }

    /// CancelOrderByClientId's 4 accounts.
    pub fn cancel_accounts(&self, t: &Trader) -> Vec<AccountMeta> {
        vec![
            AccountMeta::new_readonly(self.market, false),
            AccountMeta::new(t.open_orders, false),
            AccountMeta::new(self.req_q, false),
            AccountMeta::new_readonly(t.owner.pubkey(), true),
        ]
    }

    /// A transaction for a trace: paid by a fresh funded payer, signed by it
    /// and `signers`. A signer the message names but `signers` lacks (the
    /// disable authority) keeps an empty signature: run with sigverify off.
    pub fn tx(
        &mut self,
        data: Vec<u8>,
        accounts: Vec<AccountMeta>,
        signers: &[&Keypair],
    ) -> Transaction {
        let payer = Keypair::new();
        self.svm
            .airdrop(&payer.pubkey(), 1_000_000_000)
            .expect("airdrop");
        let ix = Instruction {
            program_id: PROGRAM,
            accounts,
            data,
        };
        let mut tx = Transaction::new_with_payer(&[ix], Some(&payer.pubkey()));
        let mut all: Vec<&Keypair> = vec![&payer];
        all.extend_from_slice(signers);
        tx.partial_sign(&all, self.svm.latest_blockhash());
        tx
    }

    /// `DisableMarket` signed (in the message) by `authority`, with no key:
    /// only valid when the SVM skips signature verification.
    pub fn disable_tx(&mut self, authority: Address) -> Transaction {
        let accounts = vec![
            AccountMeta::new(self.market, false),
            AccountMeta::new_readonly(authority, true),
        ];
        self.tx(DISABLE_MARKET.to_vec(), accounts, &[])
    }

    /// Turn signature verification off for the rest of this world (the
    /// program still checks `is_signer` and the authority key).
    pub fn without_sigverify(&mut self) {
        let svm = std::mem::take(&mut self.svm);
        self.svm = svm.with_sigverify(false);
    }

    pub fn data(&self, key: &Address) -> Vec<u8> {
        self.svm.get_account(key).expect("account").data
    }

    /// Overwrite bytes of an account in place (a mock: seated state, not a
    /// program write).
    pub fn plant(&mut self, key: &Address, at: usize, bytes: &[u8]) {
        let mut account = self.svm.get_account(key).expect("account");
        account.data[at..at + bytes.len()].copy_from_slice(bytes);
        self.svm.set_account(*key, account).expect("plant");
    }
}
