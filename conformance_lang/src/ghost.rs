//! Ghost fields — facts an Observe step **computes** about a photo (a derived
//! address, an expected balance), as opposed to facts a message carries.
//!
//! A ghost lives in the same photo, but its name is not a message name: it is
//! derived from its **writer**. `GhostNs::derive(descriptor)` hashes the
//! step's declared contract; every key in the namespace starts with `#` and
//! that sigil is refused at the message seat (`from_json`, `joined`). So no
//! decoded field can collide with a ghost, and no second writer can claim the
//! namespace — the name itself says who administers it, with no registry.
//!
//! The division of labor is unchanged: the step computes (consumer code, the
//! trusted side), Eval only compares — `eq_field(ns.key("amount"))` is an
//! ordinary rule on an ordinary place. A step that cannot read what it needs
//! writes nothing, and the rule stays open: never a guess.

use sha2::{Digest, Sha256};

use crate::ir::ValueCtx;
use crate::observe::Fact;

/// A writer-derived namespace for ghost fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhostNs {
    hex: String,
}

impl GhostNs {
    /// Derive the namespace from the writer's descriptor — the step's
    /// contract as canonical text. Same descriptor, same namespace; any
    /// other writer lands elsewhere.
    pub fn derive(descriptor: &str) -> Self {
        let digest = Sha256::digest(descriptor.as_bytes());
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        GhostNs { hex }
    }

    /// The full self-addressing id of the writer: `sha256:<64 hex>`.
    pub fn id(&self) -> String {
        format!("sha256:{}", self.hex)
    }

    /// The photo key of one member: `#<12 hex>/<member>`. The short prefix is
    /// display; collisions are a property of the full hash, which `id()`
    /// keeps. `/` keeps the member out of dotted-path resolution: a ghost key
    /// is always one flat key, found exactly.
    pub fn key(&self, member: &str) -> String {
        format!("#{}/{member}", &self.hex[..12])
    }
}

impl ValueCtx {
    /// One computed fact, under its writer's name. The only door to a `#` key.
    pub fn ghost(self, ns: &GhostNs, member: &str, fact: Fact) -> Self {
        self.put(&ns.key(member), fact)
    }
}
