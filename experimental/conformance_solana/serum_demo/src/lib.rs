//! Serum DEX (deprecated v1 deployment) `MarketState`, written by hand.
//!
//! Serum predates Anchor: there is no IDL. The layout is
//! `serum_dex::state::MarketState` (`#[repr(packed)]` u64 words inside the
//! `b"serum"` … `b"padding"` frame), checked against serum-dex `state.rs` and
//! serum-ts `_MARKET_STAT_LAYOUT_V1`. The v1 deployment
//! (`4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn`, layout version 1) has no
//! `referrer_rebates_accrued` word: 5 + 46·8 + 7 = 380 bytes.
//!
//! Three Observe pieces, one Eval:
//! - `market_schema` judges one market photo (with tiling, `width = 380`);
//! - `market_and_vaults` joins the market and its two vault token accounts
//!   into one photo and runs the vault-signer step, which writes a ghost;
//! - `market_vaults_schema` compares across the parts and against the ghost.

use conformance_lang::{
    defined, eq_field, is, joined, one_of, range, Atom, Fact, GhostNs, Kind, Partial, Range,
    Schema, Slot, ValueCtx,
};
use solana_observe::{account_field, observe_envelope, path_field, AccountEnvelope, Codec, Codecs};

/// The deprecated Serum DEX deployment (serum-ts layout version 1).
pub const SERUM_DEX_V1: &str = "4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn";

/// `MarketState` V1 with its padding frame.
pub const MARKET_LEN: usize = 380;

/// `ACCOUNT_HEAD_PADDING`, hex.
pub const HEAD_PADDING_HEX: &str = "736572756d";
/// `ACCOUNT_TAIL_PADDING`, hex.
pub const TAIL_PADDING_HEX: &str = "70616464696e67";

/// Byte offsets of the fields a test or step needs by number.
pub mod offset {
    pub const ACCOUNT_FLAGS: usize = 5;
    pub const OWN_ADDRESS: usize = 13;
    pub const VAULT_SIGNER_NONCE: usize = 45;
    pub const COIN_VAULT: usize = 117;
    pub const PC_VAULT: usize = 165;
    pub const FEE_RATE_BPS: usize = 365;
    pub const TAIL: usize = 373;
}

/// `serum_dex::state::MarketState` (v1, 380 bytes).
///
/// Laws:
/// - the padding frame: `head ∈ {"serum"}`, `tail ∈ {"padding"}`
///   (`check_account_padding`);
/// - `account_flags ∈ {3, 131}`: `Initialized | Market`, or that plus
///   `Disabled` — a disabled market is still legal state;
/// - `own_address == address`: the market names itself, and `address` is
///   what the fetcher asked the chain for (the fake-market class);
/// - `owner_program ∈ {SERUM_DEX_V1}`: `MarketState::load` checks
///   `market_account.owner == program_id`;
/// - `coin_lot_size`, `pc_lot_size`: integers ≥ 1;
/// - `fee_rate_bps ∈ [0, 10000]`: a fee over 100% is Known-illegal;
/// - every pubkey slot is defined.
///
/// `address` and `owner_program` are path fields: seated by the fetcher
/// (`observe_market`), not read from the data.
pub fn market_schema() -> (Schema, Codecs) {
    let lots = || {
        vec![
            is(Kind::Integer),
            range(Range {
                ge: Some(1.0),
                ..Default::default()
            }),
        ]
    };
    let fields = vec![
        path_field("owner_program", vec![one_of(&[SERUM_DEX_V1])]),
        account_field("head", 0, 5, vec![one_of(&[HEAD_PADDING_HEX])]),
        account_field("account_flags", 5, 8, vec![one_of(&["3", "131"])]),
        account_field("own_address", 13, 32, vec![defined(), eq_field("address")]),
        account_field("vault_signer_nonce", 45, 8, vec![]),
        account_field("coin_mint", 53, 32, vec![defined()]),
        account_field("pc_mint", 85, 32, vec![defined()]),
        account_field("coin_vault", 117, 32, vec![defined()]),
        account_field("coin_deposits_total", 149, 8, vec![]),
        account_field("coin_fees_accrued", 157, 8, vec![]),
        account_field("pc_vault", 165, 32, vec![defined()]),
        account_field("pc_deposits_total", 197, 8, vec![]),
        account_field("pc_fees_accrued", 205, 8, vec![]),
        account_field("pc_dust_threshold", 213, 8, vec![]),
        account_field("req_q", 221, 32, vec![defined()]),
        account_field("event_q", 253, 32, vec![defined()]),
        account_field("bids", 285, 32, vec![defined()]),
        account_field("asks", 317, 32, vec![defined()]),
        account_field("coin_lot_size", 349, 8, lots()),
        account_field("pc_lot_size", 357, 8, lots()),
        account_field(
            "fee_rate_bps",
            365,
            8,
            vec![range(Range {
                ge: Some(0.0),
                le: Some(10000.0),
                ..Default::default()
            })],
        ),
        account_field("tail", 373, 7, vec![one_of(&[TAIL_PADDING_HEX])]),
    ];
    let codecs = [
        ("head", Codec::Bytes),
        ("account_flags", Codec::U64Le),
        ("own_address", Codec::Pubkey),
        ("vault_signer_nonce", Codec::U64Le),
        ("coin_mint", Codec::Pubkey),
        ("pc_mint", Codec::Pubkey),
        ("coin_vault", Codec::Pubkey),
        ("coin_deposits_total", Codec::U64Le),
        ("coin_fees_accrued", Codec::U64Le),
        ("pc_vault", Codec::Pubkey),
        ("pc_deposits_total", Codec::U64Le),
        ("pc_fees_accrued", Codec::U64Le),
        ("pc_dust_threshold", Codec::U64Le),
        ("req_q", Codec::Pubkey),
        ("event_q", Codec::Pubkey),
        ("bids", Codec::Pubkey),
        ("asks", Codec::Pubkey),
        ("coin_lot_size", Codec::U64LeNum),
        ("pc_lot_size", Codec::U64LeNum),
        ("fee_rate_bps", Codec::U64LeNum),
        ("tail", Codec::Bytes),
    ]
    .into_iter()
    .collect();
    let schema = Schema {
        name: "serum_dex::MarketState(v1)".into(),
        width: Some(MARKET_LEN),
        fields,
        rewrites: vec![],
        rest: None,
    };
    (schema, codecs)
}

/// Photograph a market account as the fetcher holds it: the envelope, the
/// data, and `address` — the pubkey it asked the chain for.
pub fn observe_market(env: &AccountEnvelope, address: &str) -> ValueCtx {
    let (schema, codecs) = market_schema();
    observe_envelope(&schema, &codecs, env).put("address", Fact::Lit(address.into()))
}

/// The vault-signer step's namespace. Its one member is `address`.
pub fn vault_signer_ns() -> GhostNs {
    GhostNs::derive("serum:vault-signer v1")
}

/// `Pubkey::create_program_address(seeds, program_id)`: sha256 of the seeds,
/// the program id and `"ProgramDerivedAddress"`. A hash that is a point on
/// the ed25519 curve is not a program address: `None`.
pub fn create_program_address(seeds: &[&[u8]], program_id: &[u8]) -> Option<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for seed in seeds {
        hasher.update(seed);
    }
    hasher.update(program_id);
    hasher.update(b"ProgramDerivedAddress");
    let hash: [u8; 32] = hasher.finalize().into();
    let on_curve = curve25519_dalek::edwards::CompressedEdwardsY(hash)
        .decompress()
        .is_some();
    (!on_curve).then_some(hash)
}

/// The Observe step: Serum's vault signer is
/// `create_program_address([market, nonce as u64 LE], program_id)`
/// (`gen_vault_signer_key`). It reads `market.address`, `market.owner_program`
/// and `market.vault_signer_nonce` through the joined photo and writes the
/// derived key as the ghost `#…/address`.
///
/// Anything unreadable, or a hash on the curve, writes nothing: the owner
/// rules stay open. The step never guesses.
pub fn vault_signer_step(ctx: ValueCtx) -> ValueCtx {
    let read = |member: &str| -> Option<&str> {
        match ctx.read("market") {
            Slot::Present(Partial::Object(m)) => match m.read(member) {
                Slot::Present(Partial::Scalar(Atom::Str(s))) => Some(s.as_str()),
                _ => None,
            },
            _ => None,
        }
    };
    let key32 = |s: &str| -> Option<[u8; 32]> { bs58::decode(s).into_vec().ok()?.try_into().ok() };
    let derived = (|| {
        let market = key32(read("address")?)?;
        let program = key32(read("owner_program")?)?;
        let nonce: u64 = read("vault_signer_nonce")?.parse().ok()?;
        create_program_address(&[&market, &nonce.to_le_bytes()], &program)
    })();
    match derived {
        Some(key) => ctx.ghost(
            &vault_signer_ns(),
            "address",
            Fact::Lit(bs58::encode(key).into_string()),
        ),
        None => ctx,
    }
}

/// One photo: the market and its two vaults, then the vault-signer step.
/// Per-part geometry does not join; each part's own laws are judged on its
/// own photo (`market_schema`, `spl_token_account_schema`).
pub fn market_and_vaults(
    market: ValueCtx,
    coin_vault: ValueCtx,
    pc_vault: ValueCtx,
) -> Result<ValueCtx, String> {
    joined([
        ("market", market),
        ("coin_vault", coin_vault),
        ("pc_vault", pc_vault),
    ])
    .map(vault_signer_step)
}

/// Cross-account laws on the joined photo:
/// - each vault holds the market's mint for its side;
/// - each vault is owned (SPL `owner`) by the market's vault signer — the
///   ghost, never a guess.
pub fn market_vaults_schema() -> Schema {
    let signer = vault_signer_ns().key("address");
    Schema {
        name: "serum_dex::Market+vaults".into(),
        width: None,
        fields: vec![
            path_field("coin_vault.mint", vec![eq_field("market.coin_mint")]),
            path_field("pc_vault.mint", vec![eq_field("market.pc_mint")]),
            path_field("coin_vault.owner", vec![eq_field(&signer)]),
            path_field("pc_vault.owner", vec![eq_field(&signer)]),
        ],
        rewrites: vec![],
        rest: None,
    }
}
