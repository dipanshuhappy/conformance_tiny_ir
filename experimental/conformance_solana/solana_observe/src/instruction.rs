//! One instruction as one photo: program, data, and the accounts it names.

use std::collections::BTreeMap;

use conformance_lang::{AbsVal, Fact, ValueCtx};

use crate::packed::observe_packed_as;
use crate::{merge, Codec, Codecs, Layout};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountMeta {
    pub pubkey: [u8; 32],
    pub is_signer: bool,
    pub is_writable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub program_id: [u8; 32],
    pub accounts: Vec<AccountMeta>,
    pub data: Vec<u8>,
}

/// Photograph one instruction.
///
/// - `program_id`: base58.
/// - `data.<field>`: `observe_packed` over `ix.data` with `data_layouts` /
///   `data_codecs` (codec keys unprefixed); geometry is relative to the data.
/// - `accounts.<name>`: the `i`-th name is the `i`-th `AccountMeta`, a
///   `Record { pubkey, is_signer, is_writable }`. When `account_photos[i]` is
///   supplied, that account's own observed values are in the same record
///   (the meta keys win on a name clash). Geometry of the account photo is
///   not carried: a record holds values only.
/// - A name with no `AccountMeta` at its index → `accounts.<name>` `Absent`
///   (the instruction did not pass it). Metas past the last name get no write.
pub fn observe_instruction(
    data_codecs: &Codecs,
    data_layouts: &[(String, Layout)],
    ix: &Instruction,
    account_names: &[&str],
    account_photos: &[Option<ValueCtx>],
) -> ValueCtx {
    let ctx = ValueCtx::default().put("program_id", Codec::Pubkey.decode(&ix.program_id));
    let ctx = merge(ctx, observe_packed_as("data.", data_codecs, data_layouts, &ix.data));
    account_names
        .iter()
        .enumerate()
        .fold(ctx, |ctx, (i, name)| {
            let key = format!("accounts.{name}");
            let Some(meta) = ix.accounts.get(i) else {
                return ctx.put(&key, Fact::Absent);
            };
            let mut record: BTreeMap<String, AbsVal> = account_photos
                .get(i)
                .and_then(Option::as_ref)
                .map(|photo| photo.values.clone())
                .unwrap_or_default();
            record.insert("pubkey".into(), AbsVal::known(bs58::encode(meta.pubkey).into_string()));
            record.insert("is_signer".into(), AbsVal::known(meta.is_signer.to_string()));
            record.insert("is_writable".into(), AbsVal::known(meta.is_writable.to_string()));
            ctx.record(&key, record)
        })
}
