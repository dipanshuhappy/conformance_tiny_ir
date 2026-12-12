//! SPL Token / Token-2022 Schemas written by hand, and the Token-2022 TLV camera.
//!
//! Layouts are `spl_token::state::{Account, Mint, Multisig}` (no
//! discriminator, `#[repr(C)]` packed, `COption` = 4-byte LE tag).

use std::collections::{BTreeMap, BTreeSet};

use conformance_lang::{
    defined, one_of, pred_defined, pred_eq, refine, rewrite, when, Fact, Field, Locator, Schema,
    ValueCtx, WireFragment,
};

use crate::{
    account_field, coption_tag_rules, merge, observe_account, path_field, tag_field, Codec, Codecs,
};

/// SPL Token program id (base58).
pub const TOKEN_PROGRAM_ID: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";

pub const ACCOUNT_LEN: usize = 165;
pub const MINT_LEN: usize = 82;
pub const MULTISIG_LEN: usize = 355;

/// Token-2022: `AccountType` byte right after the 165-byte base.
/// `Uninitialized = 0, Mint = 1, Account = 2`.
pub const ACCOUNT_TYPE_OFFSET: usize = ACCOUNT_LEN;
/// Token-2022: first TLV entry (`u16` LE type, `u16` LE length, data).
pub const TLV_OFFSET: usize = ACCOUNT_TYPE_OFFSET + 1;

/// Token-2022 `ExtensionType` ids this camera decodes.
pub const EXT_TRANSFER_FEE_AMOUNT: u16 = 2;
pub const EXT_IMMUTABLE_OWNER: u16 = 7;
pub const EXT_MEMO_TRANSFER: u16 = 8;

/// The 165-byte `Account` base, shared by SPL Token and Token-2022.
fn token_account_base() -> (Vec<Field>, Codecs) {
    let fields = vec![
        account_field("mint", 0, 32, vec![defined()]),
        account_field("owner", 32, 32, vec![defined()]),
        account_field("amount", 64, 8, vec![]),
        account_field("delegate", 72, 36, vec![]),
        // 1 = Initialized, 2 = Frozen. 0 = Uninitialized is illegal for a live account.
        account_field("state", 108, 1, vec![one_of(&["1", "2"])]),
        account_field("is_native", 109, 12, vec![]),
        account_field("delegated_amount", 121, 8, vec![]),
        account_field("close_authority", 129, 36, vec![]),
    ];
    let codecs = [
        ("mint", Codec::Pubkey),
        ("owner", Codec::Pubkey),
        ("amount", Codec::U64Le),
        ("delegate", Codec::COptionPubkey),
        ("state", Codec::U8),
        ("is_native", Codec::COptionU64),
        ("delegated_amount", Codec::U64Le),
        ("close_authority", Codec::COptionPubkey),
    ]
    .into_iter()
    .collect();
    (fields, codecs)
}

/// SPL law: no write to `amount` while the account is Frozen.
fn frozen_amount_rewrite() -> conformance_lang::Rewrite {
    rewrite("amount", pred_eq("state", "2"), refine(|_| false).into())
}

/// SPL Token `Account` (165 bytes).
///
/// Envelope fields (photographed by `observe_envelope`):
/// `owner_program ∈ {Tokenkeg…}` — an account with this layout owned by any
/// other program is not a token account (the fake-token-account bug class);
/// `data_len ∈ {"165"}`.
pub fn spl_token_account_schema() -> (Schema, Codecs) {
    let (base, codecs) = token_account_base();
    let mut fields = vec![
        path_field("owner_program", vec![one_of(&[TOKEN_PROGRAM_ID])]),
        path_field("data_len", vec![one_of(&["165"])]),
    ];
    fields.extend(base);
    fields.extend(coption_tag_rules(&codecs));
    let schema = Schema {
        name: "spl_token::Account".into(),
        width: Some(ACCOUNT_LEN),
        fields,
        rewrites: vec![frozen_amount_rewrite()],
        rest: None,
    };
    (schema, codecs)
}

/// SPL Token `Mint` (82 bytes). Only law: `is_initialized` is true.
/// (`decimals ≤ 9` is not an SPL rule; it is not written.)
pub fn mint_schema() -> (Schema, Codecs) {
    let codecs: Codecs = [
        ("mint_authority", Codec::COptionPubkey),
        ("supply", Codec::U64Le),
        ("decimals", Codec::U8),
        ("is_initialized", Codec::Bool),
        ("freeze_authority", Codec::COptionPubkey),
    ]
    .into_iter()
    .collect();
    let mut fields = vec![
        account_field("mint_authority", 0, 36, vec![]),
        account_field("supply", 36, 8, vec![]),
        account_field("decimals", 44, 1, vec![]),
        account_field("is_initialized", 45, 1, vec![one_of(&["true"])]),
        account_field("freeze_authority", 46, 36, vec![]),
    ];
    fields.extend(coption_tag_rules(&codecs));
    let schema = Schema {
        name: "spl_token::Mint".into(),
        width: Some(MINT_LEN),
        fields,
        rewrites: vec![],
        rest: None,
    };
    (schema, codecs)
}

/// SPL Token `Multisig` (355 bytes): `m`, `n` ∈ 1..=11, initialized,
/// 11 signer slots (unused slots are zero keys; read as hex `Bytes`).
pub fn multisig_schema() -> (Schema, Codecs) {
    // m and n are counts that enter an order (`m ≤ n`), so they are numbers:
    // a range instead of a string set, and the comparison itself.
    let count = || {
        vec![
            conformance_lang::is(conformance_lang::Kind::Integer),
            conformance_lang::range(conformance_lang::Range {
                ge: Some(1.0),
                le: Some(11.0),
                ..Default::default()
            }),
        ]
    };
    let schema = Schema {
        name: "spl_token::Multisig".into(),
        width: Some(MULTISIG_LEN),
        fields: vec![
            account_field("m", 0, 1, {
                let mut rules = count();
                rules.push(conformance_lang::le_field("n"));
                rules
            }),
            account_field("n", 1, 1, count()),
            account_field("is_initialized", 2, 1, vec![one_of(&["true"])]),
            account_field("signers", 3, 32 * 11, vec![]),
        ],
        rewrites: vec![],
        rest: None,
    };
    let codecs = [
        ("m", Codec::U8Num),
        ("n", Codec::U8Num),
        ("is_initialized", Codec::Bool),
        ("signers", Codec::Bytes),
    ]
    .into_iter()
    .collect();
    (schema, codecs)
}

/// Token-2022 `Account`: the 165-byte base, then (when the account has
/// extensions) `account_type` at byte 165 and TLV extensions from byte 166.
///
/// `width = None`: the length depends on the extensions.
/// `account_type` is `"2"` (Account) when present; a 165-byte account with no
/// extensions has no type byte, so Absent is legal there.
/// Extensions are `Locator::Tag("<ExtensionType id>")` fields with no
/// invariant: they are observed, not required.
pub fn token2022_account_schema() -> (Schema, Codecs) {
    let (mut fields, mut codecs) = token_account_base();
    fields.push(account_field(
        "account_type",
        ACCOUNT_TYPE_OFFSET,
        1,
        vec![when(pred_defined("account_type"), one_of(&["2"]))],
    ));
    codecs.0.insert("account_type".into(), Codec::U8);
    fields.extend([
        tag_field(
            "transfer_fee_amount",
            &EXT_TRANSFER_FEE_AMOUNT.to_string(),
            vec![],
        ),
        tag_field("immutable_owner", &EXT_IMMUTABLE_OWNER.to_string(), vec![]),
        tag_field("memo_transfer", &EXT_MEMO_TRANSFER.to_string(), vec![]),
    ]);
    fields.extend(coption_tag_rules(&codecs));
    let schema = Schema {
        name: "spl_token_2022::Account".into(),
        width: None,
        fields,
        rewrites: vec![frozen_amount_rewrite()],
        rest: None,
    };
    (schema, codecs)
}

/// `observe_token2022` with `token2022_account_schema()`.
pub fn observe_token2022_account(bytes: &[u8]) -> ValueCtx {
    let (schema, codecs) = token2022_account_schema();
    observe_token2022(&schema, &codecs, bytes)
}

/// Photograph a Token-2022 account: `observe_account` for the fixed fields,
/// then walk the TLV entries from byte 166.
///
/// Each entry is one `WireFragment::emit(key, 4 + len)`; the fragments are
/// concatenated in wire order and seated at byte 166 (pos 167). The key is the
/// Schema field whose `Locator::Tag` is the entry's type id, else `tlv.<id>`
/// (the entry is still on the wire; the Schema just does not name it).
///
/// Value per entry: the decoded `Fact::Record` for the extension types this
/// camera knows, `Unknown` for any other type or a body of the wrong length.
/// The walk ends at the end of the buffer or at type 0 (Uninitialized).
/// - An entry whose declared length runs past the buffer → that key `Absent`
///   (no geometry), and the walk stops: later entries are unobserved.
/// - A header cut short (1–3 bytes left) stops the walk the same way.
/// - When the walk finished, every Tag field it did not meet is `Absent`; when
///   it stopped early, those fields get no write (we could not look).
pub fn observe_token2022(schema: &Schema, codecs: &Codecs, bytes: &[u8]) -> ValueCtx {
    let tags: BTreeMap<&str, &str> = schema
        .fields
        .iter()
        .filter_map(|f| match &f.locator {
            Locator::Tag(tag) => Some((tag.as_str(), f.name.as_str())),
            _ => None,
        })
        .collect();

    let mut fragment = WireFragment::empty();
    let mut values: Vec<(String, Fact)> = Vec::new();
    let mut met: BTreeSet<String> = BTreeSet::new();
    let mut rest = bytes.get(TLV_OFFSET..).unwrap_or(&[]);
    let finished = loop {
        let [t0, t1, l0, l1, ..] = *rest else {
            break rest.is_empty();
        };
        let ty = u16::from_le_bytes([t0, t1]);
        if ty == 0 {
            break true;
        }
        let len = usize::from(u16::from_le_bytes([l0, l1]));
        let id = ty.to_string();
        let key = tags
            .get(id.as_str())
            .map_or_else(|| format!("tlv.{id}"), |name| name.to_string());
        met.insert(id);
        let Some(body) = rest.get(4..4 + len) else {
            values.push((key, Fact::Absent));
            break false;
        };
        fragment = fragment.concat(WireFragment::emit(&key, 4 + len));
        values.push((key, decode_extension(ty, body)));
        rest = &rest[4 + len..];
    };
    if finished {
        for (tag, name) in &tags {
            if !met.contains(*tag) {
                values.push((name.to_string(), Fact::Absent));
            }
        }
    }

    let tlv = values
        .into_iter()
        .fold(fragment.observe(TLV_OFFSET + 1), |ctx, (key, fact)| {
            ctx.put(&key, fact)
        });
    merge(observe_account(schema, codecs, bytes), tlv)
}

fn decode_extension(ty: u16, body: &[u8]) -> Fact {
    let record = |pairs: Vec<(&str, Fact)>| {
        Fact::Record(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    };
    match (ty, body.len()) {
        (EXT_TRANSFER_FEE_AMOUNT, 8) => {
            record(vec![("withheld_amount", Codec::U64Le.decode(body))])
        }
        (EXT_IMMUTABLE_OWNER, 0) => record(vec![]),
        (EXT_MEMO_TRANSFER, 1) => record(vec![(
            "require_incoming_transfer_memos",
            Codec::Bool.decode(body),
        )]),
        _ => Fact::Unknown,
    }
}
