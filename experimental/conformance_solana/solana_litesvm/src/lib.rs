//! LiteSVM trace camera: a **sequence** of real transactions, photographed
//! one transition at a time, with history folded into ghosts.
//!
//! Window = a `prev` part the camera seats; history = ghosts the camera folds
//! while it walks; the schema stays nominal (the fold-camera direction in
//! NOTES, now built). There is no step clock, no fold vocabulary in Eval: a
//! rule on `prev.amount` is an ordinary path, a rule on a history ghost is an
//! ordinary rule on an ordinary `#` place.
//!
//! Like every camera here, it only emits photos. It never decides Pass /
//! Fail; the same Schema · Eval that scores hand-fed bytes scores these.

use litesvm::LiteSVM;
use solana_address::Address;
use solana_observe::{observe_account, observe_packed, Codecs, Layout};
use solana_transaction::Transaction;
use tiny_ir::{joined, Fact, GhostNs, Partial, Schema, Slot, ValueCtx};

/// What the camera saw: one transition photo per transaction, in order, and
/// one photo of the history ghosts it folded on the way.
#[derive(Debug, Clone)]
pub struct Trace {
    pub steps: Vec<ValueCtx>,
    pub summary: ValueCtx,
}

/// The namespace of the close-then-resurrect fold.
pub fn close_resurrection_ns() -> GhostNs {
    GhostNs::derive("solana:trace close-resurrection v1")
}

/// The fold's one member: `"true"` / `"false"`, written only once the trace
/// closed the watched account.
pub const RESURRECTED_AFTER_CLOSE: &str = "resurrected_after_close";

/// Execute `txs` **in order** on `svm` and photograph `watched` around each.
///
/// Step `i` is one photo, `joined` from the parts the camera could read:
///
/// - `pre`: `observe_account` over `watched`'s data before tx `i` — only when
///   the ledger holds the account (no account, no `pre`).
/// - `data`: `observe_packed` over the instruction data of tx `i`'s one
///   instruction to `program` that names `watched` — bare members, read as
///   `data.<field>`. None or several such instructions → no `data`: which
///   instruction the layout describes is not known, and it is not guessed.
/// - `post`: `observe_account` after tx `i`, **only** when the tx succeeded.
///   An account the ledger no longer holds is photographed as zero bytes —
///   every field Absent: the camera looked and it is gone.
/// - `prev`: the last `post` the camera seated before step `i` (the previous
///   step's, or the last successful one's after a failed step). Step 0 has
///   none.
///
/// The summary holds the history ghosts (`close_resurrection_ns()`).
/// `Err` is wiring from `joined` (a clash of part names), never a verdict.
#[allow(clippy::too_many_arguments)]
pub fn observe_trace(
    svm: &mut LiteSVM,
    txs: impl IntoIterator<Item = Transaction>,
    watched: &Address,
    program: &Address,
    schema: &Schema,
    codecs: &Codecs,
    data_codecs: &Codecs,
    data_layouts: &[(String, Layout)],
) -> Result<Trace, String> {
    let photo = |svm: &LiteSVM| {
        svm.get_account(watched)
            .map(|a| observe_account(schema, codecs, &a.data))
    };
    let mut steps = Vec::new();
    let mut prev: Option<ValueCtx> = None;
    let mut fold = CloseResurrection::default();

    for tx in txs {
        let pre = photo(svm);
        let data = instruction_data(&tx, watched, program)
            .map(|bytes| observe_packed(data_codecs, data_layouts, bytes));
        let ok = svm.send_transaction(tx).is_ok();
        let post = ok.then(|| photo(svm).unwrap_or_else(|| observe_account(schema, codecs, &[])));

        fold.see(pre.as_ref(), post.as_ref());

        let step = joined(
            [
                ("pre", pre),
                ("data", data),
                ("post", post.clone()),
                ("prev", prev.clone()),
            ]
            .into_iter()
            .filter_map(|(name, part)| part.map(|p| (name, p))),
        )?;
        steps.push(step);
        if post.is_some() {
            prev = post;
        }
    }

    Ok(Trace {
        steps,
        summary: fold.write(ValueCtx::default()),
    })
}

/// The data of the one instruction in `tx` that calls `program` and names
/// `watched`. Zero or several → `None`.
fn instruction_data<'t>(
    tx: &'t Transaction,
    watched: &Address,
    program: &Address,
) -> Option<&'t [u8]> {
    let keys = &tx.message.account_keys;
    let key = |i: u8| keys.get(usize::from(i));
    let mut hits = tx.message.instructions.iter().filter(|ix| {
        key(ix.program_id_index) == Some(program)
            && ix.accounts.iter().any(|&i| key(i) == Some(watched))
    });
    match (hits.next(), hits.next()) {
        (Some(ix), None) => Some(&ix.data),
        _ => None,
    }
}

/// How a photo of the watched account reads, for the fold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    /// Some field is Known: the account is there.
    Alive,
    /// Every field Absent: no account, or no data.
    Gone,
    /// Neither: the camera cannot say.
    Unreadable,
}

fn seen(photo: &ValueCtx) -> Seen {
    let vals = || photo.root.fields.values();
    if vals().any(|v| matches!(v, Slot::Present(Partial::Scalar(_)))) {
        Seen::Alive
    } else if photo.root.fields.is_empty() || !vals().all(|v| matches!(v, Slot::Absent)) {
        Seen::Unreadable
    } else {
        Seen::Gone
    }
}

/// The close-then-resurrect fold, by hand. Closed = a successful step's
/// `post` is Gone after the account was seen Alive (what SPL `CloseAccount`
/// leaves). After a close, a later `post` that is Alive → resurrected.
#[derive(Debug, Default)]
struct CloseResurrection {
    existed: bool,
    closed: bool,
    resurrected: bool,
    /// A post after the close the camera could not read: "false" would be a
    /// guess, unless a later post shows it Alive.
    unread_after_close: bool,
}

impl CloseResurrection {
    fn see(&mut self, pre: Option<&ValueCtx>, post: Option<&ValueCtx>) {
        if pre.map(seen) == Some(Seen::Alive) {
            self.existed = true;
        }
        let Some(post) = post else { return };
        match seen(post) {
            Seen::Alive if self.closed => self.resurrected = true,
            Seen::Alive => self.existed = true,
            Seen::Gone if self.existed => self.closed = true,
            Seen::Unreadable if self.closed => self.unread_after_close = true,
            _ => {}
        }
    }

    /// Never closed → nothing: the question never arose, and the rule on it
    /// stays open.
    fn write(&self, ctx: ValueCtx) -> ValueCtx {
        let answer = match (self.closed, self.resurrected, self.unread_after_close) {
            (false, _, _) => return ctx,
            (true, true, _) => "true",
            (true, false, true) => return ctx,
            (true, false, false) => "false",
        };
        ctx.ghost(
            &close_resurrection_ns(),
            RESURRECTED_AFTER_CLOSE,
            Fact::Lit(answer.into()),
        )
    }
}
