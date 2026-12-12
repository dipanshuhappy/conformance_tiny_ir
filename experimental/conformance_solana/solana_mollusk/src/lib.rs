//! Mollusk camera: one instruction executed by the real program, photographed
//! as one transition — `joined([pre, data, post])`.
//!
//! The camera only emits photos. It never decides pass / fail; the same
//! Schema · Eval that scores hand-fed bytes scores these.
//!
//! Why `data` is `observe_packed`, not `observe_instruction`: in a joined
//! photo the part name supplies the prefix and members are bare. Eval walks
//! `data.amount` one segment at a time, so a flat dotted member (the
//! `"data.amount"` that `observe_instruction` writes) inside part `data` is
//! unreachable by design — one path, one meaning. The instruction's account
//! metas are therefore not seated here; rules on them stay open. If they are
//! wanted, the shape is a fourth part `accounts` whose members are bare
//! account names holding `{ pubkey, is_signer, is_writable }` records.

use conformance_lang::{joined, Schema, ValueCtx};
use mollusk_svm::Mollusk;
use solana_account::Account;
use solana_instruction::Instruction;
use solana_observe::{observe_account, observe_packed, Codecs, Layout};
use solana_pubkey::Pubkey;

/// Execute `ix` under `mollusk` and photograph the `watched` account around it.
///
/// - `pre`: `observe_account` over `watched`'s data in `accounts`, before the
///   run. Not in `accounts` → no `pre` part (unobserved, not absent).
/// - `data`: `observe_packed` over `ix.data` with `data_layouts` /
///   `data_codecs` — the instruction's arguments, read as `data.<field>`.
/// - `post`: `observe_account` over `watched`'s data in the resulting accounts —
///   **only** when the program succeeded. A failed run or a missing resulting
///   account seats no `post` part: the rules that need it stay open.
///
/// `Err` is wiring from `joined` (a clash of part names), never a verdict.
#[allow(clippy::too_many_arguments)]
pub fn observe_execution(
    mollusk: &Mollusk,
    ix: &Instruction,
    accounts: &[(Pubkey, Account)],
    watched: &Pubkey,
    schema: &Schema,
    codecs: &Codecs,
    data_codecs: &Codecs,
    data_layouts: &[(String, Layout)],
) -> Result<ValueCtx, String> {
    let photo = |found: Option<&Account>| found.map(|a| observe_account(schema, codecs, &a.data));

    let pre = photo(accounts.iter().find(|(k, _)| k == watched).map(|(_, a)| a));
    let data = observe_packed(data_codecs, data_layouts, &ix.data);

    let result = mollusk.process_instruction(ix, accounts);
    let post = if result.raw_result.is_ok() {
        photo(result.get_account(watched))
    } else {
        None
    };

    joined(
        [("pre", pre), ("data", Some(data)), ("post", post)]
            .into_iter()
            .filter_map(|(name, part)| part.map(|p| (name, p))),
    )
}
