//! Observe: Serum v1 bytes → photos. Nothing here decides a verdict.
//!
//! Two readings of one `u64` word, named apart in the photo:
//!
//! - `<word>` via `Codec::U64LeNum` — a number, so it can enter an order
//!   (`le_field`, `range`, `multiple_of`); `Unknown` above 2^53;
//! - `<word>_dec` via `Codec::U64Le` — the decimal digits, exact at any
//!   size, for `eq_field` only (digits have no order).
//!
//! A ghost never reads a number back out of a photo: it reads the **bytes**
//! (`Snapshot`), computes exactly, and writes through `arith::exact_num` /
//! `arith::exact_dec`.

use solana_observe::{account_field, observe_account, Codec, Codecs};
use tiny_ir::{joined, Schema, ValueCtx};

use crate::arith::word;

/// `MarketState` v1 word offsets (`serum_demo::market_schema`).
pub mod market {
    pub const COIN_DEPOSITS_TOTAL: usize = 149;
    pub const COIN_FEES_ACCRUED: usize = 157;
    pub const PC_DEPOSITS_TOTAL: usize = 197;
    pub const PC_FEES_ACCRUED: usize = 205;
    pub const PC_DUST_THRESHOLD: usize = 213;
    pub const COIN_LOT_SIZE: usize = 349;
    pub const PC_LOT_SIZE: usize = 357;
    pub const FEE_RATE_BPS: usize = 365;
}

/// SPL token account `amount`.
pub const TOKEN_AMOUNT: usize = 64;

/// `OpenOrders` v1 (after the 5-byte `serum` head): flags 8, market 32,
/// owner 32, then the four native balances.
pub mod open_orders {
    pub const NATIVE_COIN_FREE: usize = 77;
    pub const NATIVE_COIN_TOTAL: usize = 85;
    pub const NATIVE_PC_FREE: usize = 93;
    pub const NATIVE_PC_TOTAL: usize = 101;
}

/// `EventQueueHeader` (after the head): flags, head, count, seq_num; then
/// 88-byte `Event`s.
pub mod event_q {
    pub const HEAD: usize = 13;
    pub const COUNT: usize = 21;
    pub const SEQ_NUM: usize = 29;
    pub const EVENTS: usize = 37;
    pub const EVENT_LEN: usize = 88;
}

const NUM_WORDS: [(&str, usize); 8] = [
    ("coin_deposits_total", market::COIN_DEPOSITS_TOTAL),
    ("coin_fees_accrued", market::COIN_FEES_ACCRUED),
    ("pc_deposits_total", market::PC_DEPOSITS_TOTAL),
    ("pc_fees_accrued", market::PC_FEES_ACCRUED),
    ("pc_dust_threshold", market::PC_DUST_THRESHOLD),
    ("coin_lot_size", market::COIN_LOT_SIZE),
    ("pc_lot_size", market::PC_LOT_SIZE),
    ("fee_rate_bps", market::FEE_RATE_BPS),
];

/// The market's numeric words, each read twice (number, digits). No laws:
/// a camera schema is geometry and codecs. The laws live in `rules`.
pub fn numeric_market_schema() -> (Schema, Codecs) {
    let mut fields = Vec::new();
    let mut codecs = Vec::new();
    for (name, at) in NUM_WORDS {
        fields.push(account_field(name, at, 8, vec![]));
        codecs.push((name.to_string(), Codec::U64LeNum));
        let dec = format!("{name}_dec");
        fields.push(account_field(&dec, at, 8, vec![]));
        codecs.push((dec, Codec::U64Le));
    }
    let schema = Schema {
        name: "serum_numeric::MarketWords(v1)".into(),
        width: None,
        fields,
        rewrites: vec![],
        rest: None,
    };
    (schema, codecs.into_iter().collect())
}

/// An SPL token account's `amount`, read twice.
pub fn vault_schema() -> (Schema, Codecs) {
    let schema = Schema {
        name: "serum_numeric::VaultAmount".into(),
        width: None,
        fields: vec![
            account_field("amount", TOKEN_AMOUNT, 8, vec![]),
            account_field("amount_dec", TOKEN_AMOUNT, 8, vec![]),
        ],
        rewrites: vec![],
        rest: None,
    };
    let codecs = [("amount", Codec::U64LeNum), ("amount_dec", Codec::U64Le)]
        .into_iter()
        .collect();
    (schema, codecs)
}

/// The event queue's `count`, as digits (a `when` reads it as a label).
pub fn event_q_schema() -> (Schema, Codecs) {
    let schema = Schema {
        name: "serum_numeric::EventQueueHeader".into(),
        width: None,
        fields: vec![account_field("count", event_q::COUNT, 8, vec![])],
        rewrites: vec![],
        rest: None,
    };
    (schema, [("count", Codec::U64Le)].into_iter().collect())
}

/// The bytes of every account a ledger law reads, at one moment.
///
/// `open_orders` holds the open-orders accounts the camera saw.
/// `all_open_orders` says whether that is **every** open-orders account of
/// the market: the whole-ledger camera enumerates them (it created every
/// trader); a one-instruction camera holds only the accounts the
/// instruction names, and must not claim the rest.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub market: Vec<u8>,
    pub coin_vault: Vec<u8>,
    pub pc_vault: Vec<u8>,
    pub event_q: Vec<u8>,
    pub open_orders: Vec<Vec<u8>>,
    pub all_open_orders: bool,
}

impl Snapshot {
    /// One market word, exact.
    pub fn market_word(&self, at: usize) -> Option<u64> {
        word(&self.market, at)
    }

    pub fn coin_vault_amount(&self) -> Option<u64> {
        word(&self.coin_vault, TOKEN_AMOUNT)
    }

    pub fn pc_vault_amount(&self) -> Option<u64> {
        word(&self.pc_vault, TOKEN_AMOUNT)
    }

    /// The photo every ledger rule reads: `market`, `coin_vault`,
    /// `pc_vault`, `event_q`. `Err` is wiring (a part-name clash).
    pub fn photo(&self) -> Result<ValueCtx, String> {
        let (m, mc) = numeric_market_schema();
        let (v, vc) = vault_schema();
        let (q, qc) = event_q_schema();
        joined([
            ("market", observe_account(&m, &mc, &self.market)),
            ("coin_vault", observe_account(&v, &vc, &self.coin_vault)),
            ("pc_vault", observe_account(&v, &vc, &self.pc_vault)),
            ("event_q", observe_account(&q, &qc, &self.event_q)),
        ])
    }
}

/// One `Fill` event as the ELF wrote it (`state.rs` `Event`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fill {
    pub maker: bool,
    pub bid: bool,
    pub native_qty_released: u64,
    pub native_qty_paid: u64,
    pub native_fee_or_rebate: u64,
    /// `order_id >> 64`: the order's limit price, in pc lots per coin lot.
    /// For a maker this is the trade price.
    pub price: u64,
}

impl Fill {
    /// The coin side of the fill, native: what an ask paid, or a bid got.
    pub fn coin_native(&self) -> u64 {
        if self.bid {
            self.native_qty_released
        } else {
            self.native_qty_paid
        }
    }
}

const FLAG_FILL: u8 = 0x1;
const FLAG_BID: u8 = 0x4;
const FLAG_MAKER: u8 = 0x8;

/// The `Fill` events pushed with sequence numbers in `from..to` (the
/// header's `seq_num` counts every push), read from the ring. A slot the
/// bytes do not hold ends the read: what is returned is what was there.
pub fn fills_between(event_q_bytes: &[u8], from: u64, to: u64) -> Vec<Fill> {
    let (Some(head), Some(count), Some(seq)) = (
        word(event_q_bytes, event_q::HEAD),
        word(event_q_bytes, event_q::COUNT),
        word(event_q_bytes, event_q::SEQ_NUM),
    ) else {
        return vec![];
    };
    let cap = (event_q_bytes.len().saturating_sub(12 + 32) / event_q::EVENT_LEN) as u64;
    if cap == 0 {
        return vec![];
    }
    let mut out = Vec::new();
    // Only what is still in the queue can be read: seq − count .. seq.
    for s in from.max(seq.saturating_sub(count))..to.min(seq) {
        let slot = (head + count - (seq - s)) % cap;
        let at = event_q::EVENTS + slot as usize * event_q::EVENT_LEN;
        let Some(e) = event_q_bytes.get(at..at + event_q::EVENT_LEN) else {
            break;
        };
        let flags = e[0];
        if flags & FLAG_FILL == 0 {
            continue;
        }
        let w = |o: usize| word(e, o).expect("88-byte event");
        let order_id_hi = w(40);
        out.push(Fill {
            maker: flags & FLAG_MAKER != 0,
            bid: flags & FLAG_BID != 0,
            native_qty_released: w(8),
            native_qty_paid: w(16),
            native_fee_or_rebate: w(24),
            price: order_id_hi,
        });
    }
    out
}

/// The queue's `seq_num`: how many events were ever pushed.
pub fn event_seq(event_q_bytes: &[u8]) -> Option<u64> {
    word(event_q_bytes, event_q::SEQ_NUM)
}
