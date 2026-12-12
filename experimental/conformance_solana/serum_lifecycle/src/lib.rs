//! Lifecycle and layout-interpretation hunt on the deprecated Serum DEX.
//!
//! Tiny is unchanged. Everything here is a consumer: Schemas (the laws we
//! read off the program, the listing and serum-ts), Observe pieces (the
//! account camera, one identity step, two trace folds) and drivers (fixture
//! loading, the real ELF in LiteSVM). Eval is `tiny_ir::eval_schema`.
//!
//! Three readings of one market account, and which one is the program's:
//!
//! | Schema | Bytes | Who writes it |
//! |---|---|---|
//! | `v1_schema` (serum_demo's, 380) | V1 struct at 5..373, tail 373..380 | serum-ts `_MARKET_STAT_LAYOUT_V1` |
//! | `v2_schema` (388) | V1 struct, `referrer_rebates_accrued` 373..381, tail 381..388 | serum-ts `MARKET_STATE_LAYOUT_V2`, the EUqojw… program |
//! | `v1_slop_schema(len)` | V1 struct, unread `slop`, tail at `len − 7` | what the 4ckm… ELF does (observed) |

pub mod world;

use std::collections::BTreeMap;

use serum_demo::{market_schema, SERUM_DEX_V1, TAIL_PADDING_HEX};
use solana_litesvm::Trace;
use solana_observe::{account_field, observe_envelope, path_field, AccountEnvelope, Codec, Codecs};
use tiny_ir::{
    defined, eq_field, joined, one_of, pred_eq, when, AbsVal, Atom, Fact, Field, GhostNs, Schema,
    ValueCtx,
};

/// serum-ts layout version 1, second deployment (380-byte markets).
pub const SERUM_DEX_V1_BJ3J: &str = "BJ3jrUzddfuSrZHXSCxMUUQsjKEyLmuuyZebkcaFp2fg";
/// serum-ts layout version 2 (388-byte markets, `referrer_rebates_accrued`).
pub const SERUM_DEX_V2: &str = "EUqojwWA2rd19FZrzeBncJsm38Jm1hEhE3zsmX3bRc2o";
/// The 32 bytes at ELF offset 206464 of the 4ckm… program: the only key its
/// `DisableMarket` accepts (a stranger is refused with `Custom(53)`).
pub const DISABLE_AUTHORITY: &str = "5ZVJgwWxMsqXxRMYHXqMwH2hd4myX5Ef4Au2iUsuNQ7V";

/// `AccountFlag` bits.
pub mod flag {
    pub const INITIALIZED: u64 = 1;
    pub const MARKET: u64 = 2;
    pub const OPEN_ORDERS: u64 = 4;
    pub const DISABLED: u64 = 128;
}

/// V1 `MarketState` ends at byte 373; everything after is version-dependent.
pub const V1_STRUCT_END: usize = 373;
/// serum-ts V2 market length.
pub const V2_LEN: usize = 388;

/// `MarketInstruction` tags (bincode u32 after the version byte).
pub mod tag {
    pub const INITIALIZE_MARKET: &str = "0";
    pub const NEW_ORDER: &str = "1";
    pub const CANCEL_ORDER: &str = "4";
    pub const SETTLE_FUNDS: &str = "5";
    pub const CANCEL_ORDER_BY_CLIENT_ID: &str = "6";
    pub const DISABLE_MARKET: &str = "7";
    /// The instructions that only take a user's own funds out.
    pub const EXITS: [&str; 3] = [CANCEL_ORDER, SETTLE_FUNDS, CANCEL_ORDER_BY_CLIENT_ID];
}

// ------------------------------------------------------------------ schemas

/// serum_demo's V1 fields with the owner law pinned to `owners`. The tail
/// and owner fields are rebuilt by the callers that move them.
fn v1_fields(owners: &[&str]) -> (Vec<Field>, Codecs) {
    let (schema, codecs) = market_schema();
    let fields = schema
        .fields
        .into_iter()
        .map(|f| match f.name.as_str() {
            "owner_program" => path_field("owner_program", vec![one_of(owners)]),
            _ => f,
        })
        .collect();
    (fields, codecs)
}

/// serum-ts V1: serum_demo's `market_schema` (380 bytes), owned by `owners`.
pub fn v1_schema(owners: &[&str]) -> (Schema, Codecs) {
    let (fields, codecs) = v1_fields(owners);
    let schema = Schema {
        name: "serum_dex::MarketState(v1)".into(),
        width: Some(serum_demo::MARKET_LEN),
        fields,
        rewrites: vec![],
        rest: None,
    };
    (schema, codecs)
}

/// The V1 fields before byte 373, then whatever `after` lays out.
fn v1_prefix_then(
    owners: &[&str],
    name: &str,
    width: usize,
    after: Vec<(Field, Codec)>,
) -> (Schema, Codecs) {
    let (fields, mut codecs) = v1_fields(owners);
    let mut fields: Vec<Field> = fields.into_iter().filter(|f| f.name != "tail").collect();
    codecs.0.remove("tail");
    for (field, codec) in after {
        codecs.0.insert(field.name.clone(), codec);
        fields.push(field);
    }
    let schema = Schema {
        name: name.into(),
        width: Some(width),
        fields,
        rewrites: vec![],
        rest: None,
    };
    (schema, codecs)
}

/// serum-ts V2 (388 bytes): the V1 struct, `referrer_rebates_accrued`
/// (defined: a V2 market has the word), then the tail. Owned by the V2
/// program — the layout is a fact of the program, not of the length.
pub fn v2_schema() -> (Schema, Codecs) {
    v1_prefix_then(
        &[SERUM_DEX_V2],
        "serum_dex::MarketState(v2)",
        V2_LEN,
        vec![
            (
                account_field(
                    "referrer_rebates_accrued",
                    V1_STRUCT_END,
                    8,
                    vec![defined()],
                ),
                Codec::U64Le,
            ),
            (
                account_field(
                    "tail",
                    V1_STRUCT_END + 8,
                    7,
                    vec![one_of(&[TAIL_PADDING_HEX])],
                ),
                Codec::Bytes,
            ),
        ],
    )
}

/// What the 4ckm… ELF reads (observed, `elf_*` tests): head, the V1 struct,
/// then `len − 380` bytes of `slop` it never reads or writes, then the tail
/// at `len − 7`. `slop` has no law: the program gives it none. `len` is a
/// multiple of 8 plus 4 and at least 380 (the ELF's own checks).
pub fn v1_slop_schema(len: usize) -> (Schema, Codecs) {
    assert!(
        len >= serum_demo::MARKET_LEN && len % 8 == 4,
        "not a V1 market length: {len}"
    );
    let slop = len - serum_demo::MARKET_LEN;
    let mut after = vec![];
    if slop > 0 {
        after.push((
            account_field("slop", V1_STRUCT_END, slop, vec![]),
            Codec::Bytes,
        ));
    }
    after.push((
        account_field("tail", len - 7, 7, vec![one_of(&[TAIL_PADDING_HEX])]),
        Codec::Bytes,
    ));
    v1_prefix_then(
        &[SERUM_DEX_V1],
        &format!("serum_dex::MarketState(v1, {len} bytes)"),
        len,
        after,
    )
}

/// The protocol reading for an account: the layout is chosen by the
/// **owner**, and for the 4ckm… program by the length too (it accepts slop).
/// `None`: no schema here describes it.
pub fn protocol_schema(owner: &str, len: usize) -> Option<(Schema, Codecs)> {
    match (owner, len) {
        (SERUM_DEX_V1, 380) => Some(v1_schema(&[SERUM_DEX_V1])),
        (SERUM_DEX_V1, n) if n > 380 && n % 8 == 4 => Some(v1_slop_schema(n)),
        (SERUM_DEX_V1_BJ3J, 380) => Some(v1_schema(&[SERUM_DEX_V1_BJ3J])),
        (SERUM_DEX_V2, 388) => Some(v2_schema()),
        _ => None,
    }
}

/// The naive consumer's schema: the same slots, **no frame and no owner**
/// (head, tail and `owner_program` dropped). It reads every named field and
/// cannot tell which version it is looking at.
pub fn naive(schema: &Schema) -> Schema {
    Schema {
        name: format!("naive {}", schema.name),
        fields: schema
            .fields
            .iter()
            .filter(|f| !matches!(f.name.as_str(), "head" | "tail" | "owner_program"))
            .cloned()
            .collect(),
        ..schema.clone()
    }
}

/// A reader that pads a short buffer with zeros (the `Buffer.alloc(len)` +
/// copy idiom) instead of failing.
pub fn zero_extend(bytes: &[u8], len: usize) -> Vec<u8> {
    let mut out = bytes.to_vec();
    out.resize(len.max(bytes.len()), 0);
    out
}

/// Photograph a market as the fetcher holds it: envelope, data, and the
/// `address` it asked for.
pub fn observe(schema: &Schema, codecs: &Codecs, env: &AccountEnvelope, address: &str) -> ValueCtx {
    observe_envelope(schema, codecs, env).put("address", Fact::Lit(address.into()))
}

/// The value a photo holds at `field`, as text.
pub fn known<'a>(ctx: &'a ValueCtx, field: &str) -> Option<&'a str> {
    match ctx.values.get(field)? {
        AbsVal::Known(Atom::Str(s)) => Some(s),
        _ => None,
    }
}

// ------------------------------------------------------------------- policy

/// One serum-ts listing entry, seen whole: `name`, `deprecated`, `program_id`.
pub fn listing_photo(name: &str, deprecated: bool, program_id: &str) -> ValueCtx {
    let mut ctx = ValueCtx::default()
        .put("name", Fact::Lit(name.into()))
        .put("deprecated", Fact::Lit(deprecated.to_string()))
        .put("program_id", Fact::Lit(program_id.into()));
    ctx.whole = true;
    ctx
}

/// The policy law, on the joined photo `{listing, market}`:
/// - `deprecated ⇒ Disabled`: a market the listing calls deprecated has
///   `account_flags = Initialized | Market | Disabled` (131);
/// - the listing names the program that really owns the market.
///
/// The program never reads the listing. A market with no listing leaves the
/// `when` undecided — unlisted is not "not deprecated".
pub fn deprecated_policy_schema() -> Schema {
    Schema {
        name: "policy: deprecated ⇒ Disabled".into(),
        width: None,
        fields: vec![
            path_field(
                "market.account_flags",
                vec![when(
                    pred_eq("listing.deprecated", "true"),
                    one_of(&["131"]),
                )],
            ),
            path_field("listing.program_id", vec![eq_field("market.owner_program")]),
        ],
        rewrites: vec![],
        rest: None,
    }
}

// ----------------------------------------------------------------- identity

/// The sides step's namespace: `vaults_distinct`, `mints_distinct`.
pub fn sides_ns() -> GhostNs {
    GhostNs::derive("serum:lifecycle market-sides v1")
}

/// Observe step: does the market name two different vaults and two
/// different mints? Reads `coin_vault` / `pc_vault` / `coin_mint` /
/// `pc_mint` of one market photo; a side it cannot read writes nothing.
pub fn sides_step(ctx: ValueCtx) -> ValueCtx {
    let pair = |a: &str, b: &str| Some((known(&ctx, a)?.to_owned(), known(&ctx, b)?.to_owned()));
    let vaults = pair("coin_vault", "pc_vault");
    let mints = pair("coin_mint", "pc_mint");
    let ns = sides_ns();
    let mut ctx = ctx.clone();
    for (member, p) in [("vaults_distinct", vaults), ("mints_distinct", mints)] {
        if let Some((a, b)) = p {
            ctx = ctx.ghost(&ns, member, Fact::Lit((a != b).to_string()));
        }
    }
    ctx
}

/// A market has two sides: two vaults, two mints. The instruction's own
/// account list says so ("spl-token account for the coin currency" / "…for
/// the price currency"); InitializeMarket does not check it.
pub fn sides_schema() -> Schema {
    let ns = sides_ns();
    Schema {
        name: "identity: a market has two sides".into(),
        width: None,
        fields: vec![
            path_field(&ns.key("vaults_distinct"), vec![one_of(&["true"])]),
            path_field(&ns.key("mints_distinct"), vec![one_of(&["true"])]),
        ],
        rewrites: vec![],
        rest: None,
    }
}

/// Identity is frozen: once a market exists, a step that the program
/// accepts leaves every identity slot as the last seen state (`prev`) had it.
/// A step with no `post` (refused) or no `prev` (the first) leaves it open.
pub fn identity_frozen_schema() -> Schema {
    let slots = [
        "own_address",
        "vault_signer_nonce",
        "coin_mint",
        "pc_mint",
        "coin_vault",
        "pc_vault",
        "req_q",
        "event_q",
        "bids",
        "asks",
        "coin_lot_size",
        "pc_lot_size",
        "fee_rate_bps",
    ];
    Schema {
        name: "lifecycle: market identity is frozen".into(),
        width: None,
        fields: slots
            .iter()
            .map(|s| path_field(&format!("post.{s}"), vec![eq_field(&format!("prev.{s}"))]))
            .collect(),
        rewrites: vec![],
        rest: None,
    }
}

// -------------------------------------------------------------------- folds

fn part<'a>(step: &'a ValueCtx, name: &str) -> Option<&'a BTreeMap<String, AbsVal>> {
    match step.values.get(name)? {
        AbsVal::Record(m) | AbsVal::Whole(m) => Some(m),
        _ => None,
    }
}

fn member<'a>(step: &'a ValueCtx, name: &str, field: &str) -> Option<&'a str> {
    match part(step, name)?.get(field)? {
        AbsVal::Known(Atom::Str(s)) => Some(s),
        _ => None,
    }
}

fn flags(step: &ValueCtx, name: &str) -> Option<u64> {
    member(step, name, "account_flags")?.parse().ok()
}

/// The re-init fold's namespace.
pub fn reinit_ns() -> GhostNs {
    GhostNs::derive("serum:lifecycle re-init v1")
}

/// The re-init fold's one member.
pub const REINIT_ACCEPTED: &str = "reinit_accepted";

/// Re-init, by hand, in the CloseResurrection pattern. Once some `post`
/// showed the market Initialized, a later InitializeMarket (`data.tag = 0`)
/// that the program **accepted** → `"true"`; refused → `"false"`. No such
/// attempt → nothing written: the question never arose, the rule stays open.
/// An attempt whose data the camera could not read counts as no attempt.
pub fn reinit_fold(trace: &Trace) -> ValueCtx {
    let mut was_initialized = false;
    let mut answer: Option<bool> = None;
    for step in &trace.steps {
        let is_init = member(step, "data", "tag") == Some(tag::INITIALIZE_MARKET);
        let accepted = step.values.contains_key("post");
        if is_init && was_initialized {
            answer = Some(answer.unwrap_or(false) || accepted);
        }
        if flags(step, "post").is_some_and(|f| f & flag::INITIALIZED != 0) {
            was_initialized = true;
        }
    }
    match answer {
        None => ValueCtx::default(),
        Some(a) => {
            ValueCtx::default().ghost(&reinit_ns(), REINIT_ACCEPTED, Fact::Lit(a.to_string()))
        }
    }
}

/// `reinit_accepted ∈ {false}`.
pub fn reinit_schema() -> Schema {
    Schema {
        name: "lifecycle: no InitializeMarket over an initialized market".into(),
        width: None,
        fields: vec![path_field(
            &reinit_ns().key(REINIT_ACCEPTED),
            vec![one_of(&["false"])],
        )],
        rewrites: vec![],
        rest: None,
    }
}

/// Where a trace's close marker stands.
#[derive(Debug, Clone, Copy)]
pub enum Marker {
    /// Off-chain: the listing calls the market deprecated from step `k` on.
    /// The program cannot see it; the camera seats it by index.
    ListedFrom(usize),
    /// On-chain: the first step whose `post` has the Disabled bit.
    Disabled,
}

/// The after-close fold's namespace.
pub fn after_close_ns() -> GhostNs {
    GhostNs::derive("serum:lifecycle after-close v1")
}

/// A step after the marker that the program accepted **and** that changed
/// the watched account.
pub const MOVED_AFTER_CLOSE: &str = "moved_after_close";
/// An exit (cancel / settle) after the marker that the program refused.
pub const EXIT_REFUSED_AFTER_CLOSE: &str = "exit_refused_after_close";

/// The after-close fold, in the CloseResurrection pattern. Steps strictly
/// after the marker are read:
/// - accepted with `post ≠ pre` → moved;
/// - an exit tag (`tag::EXITS`) with no `post` → exit refused.
///
/// Marker never reached → nothing written. Exits never tried after it →
/// `exit_refused_after_close` not written (the question never arose).
pub fn after_close_fold(trace: &Trace, marker: Marker) -> ValueCtx {
    let start = match marker {
        Marker::ListedFrom(k) => (k <= trace.steps.len()).then_some(k),
        Marker::Disabled => trace
            .steps
            .iter()
            .position(|s| flags(s, "post").is_some_and(|f| f & flag::DISABLED != 0))
            .map(|i| i + 1),
    };
    let Some(start) = start else {
        return ValueCtx::default();
    };
    let (mut moved, mut exit_tried, mut exit_refused) = (false, false, false);
    for step in &trace.steps[start..] {
        if let (Some(pre), Some(post)) = (part(step, "pre"), part(step, "post")) {
            moved |= pre != post;
        }
        if member(step, "data", "tag").is_some_and(|t| tag::EXITS.contains(&t)) {
            exit_tried = true;
            exit_refused |= !step.values.contains_key("post");
        }
    }
    let ns = after_close_ns();
    let ctx = ValueCtx::default().ghost(&ns, MOVED_AFTER_CLOSE, Fact::Lit(moved.to_string()));
    if exit_tried {
        ctx.ghost(
            &ns,
            EXIT_REFUSED_AFTER_CLOSE,
            Fact::Lit(exit_refused.to_string()),
        )
    } else {
        ctx
    }
}

/// Close means closed: nothing moves after the marker.
pub fn no_move_after_close_schema() -> Schema {
    Schema {
        name: "lifecycle: no state transition after a close marker".into(),
        width: None,
        fields: vec![path_field(
            &after_close_ns().key(MOVED_AFTER_CLOSE),
            vec![one_of(&["false"])],
        )],
        rewrites: vec![],
        rest: None,
    }
}

/// Close keeps the exit open: a user can still cancel and settle.
pub fn exit_open_after_close_schema() -> Schema {
    Schema {
        name: "lifecycle: exits stay open after a close marker".into(),
        width: None,
        fields: vec![path_field(
            &after_close_ns().key(EXIT_REFUSED_AFTER_CLOSE),
            vec![one_of(&["false"])],
        )],
        rewrites: vec![],
        rest: None,
    }
}

/// `{listing, market}` as one photo.
pub fn listed_market(listing: ValueCtx, market: ValueCtx) -> ValueCtx {
    joined([("listing", listing), ("market", market)]).expect("two names")
}

// ----------------------------------------------------------------- fixtures

/// One mainnet account from `fixtures/markets.tsv`.
#[derive(Debug, Clone)]
pub struct Fixture {
    pub pubkey: String,
    /// serum-ts name, or `(unlisted)`.
    pub name: String,
    /// serum-ts `programId`.
    pub listed_program: String,
    /// On-chain owner.
    pub owner: String,
    pub lamports: u64,
    pub slot: u64,
    pub data: Vec<u8>,
}

impl Fixture {
    pub fn listed(&self) -> bool {
        self.name != "(unlisted)"
    }

    pub fn envelope(&self) -> AccountEnvelope {
        AccountEnvelope {
            owner: key32(&self.owner),
            lamports: self.lamports,
            executable: false,
            rent_epoch: None,
            data: self.data.clone(),
        }
    }

    /// This account under `schema`.
    pub fn photo(&self, schema: &(Schema, Codecs)) -> ValueCtx {
        observe(&schema.0, &schema.1, &self.envelope(), &self.pubkey)
    }
}

/// base58 → 32 bytes.
pub fn key32(b58: &str) -> [u8; 32] {
    bs58::decode(b58)
        .into_vec()
        .expect("base58")
        .try_into()
        .expect("32 bytes")
}

/// Every account in `fixtures/markets.tsv`, its bytes from `fixtures/markets/`.
pub fn mainnet_markets() -> Vec<Fixture> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures");
    let tsv = std::fs::read_to_string(format!("{dir}/markets.tsv")).expect("markets.tsv");
    tsv.lines()
        .skip(1)
        .map(|line| {
            let c: Vec<&str> = line.split('\t').collect();
            Fixture {
                pubkey: c[0].into(),
                name: c[1].into(),
                listed_program: c[2].into(),
                owner: c[3].into(),
                lamports: c[4].parse().expect("lamports"),
                slot: c[6].parse().expect("slot"),
                data: std::fs::read(format!("{dir}/markets/{}.bin", c[0])).expect("bin"),
            }
        })
        .collect()
}

/// The one fixture with this pubkey.
pub fn fixture(pubkey: &str) -> Fixture {
    mainnet_markets()
        .into_iter()
        .find(|f| f.pubkey == pubkey)
        .unwrap_or_else(|| panic!("no fixture {pubkey}"))
}
