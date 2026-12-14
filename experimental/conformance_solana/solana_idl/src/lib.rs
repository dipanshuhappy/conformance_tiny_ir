//! IDL frontend: Anchor IDL JSON (0.30+ and legacy < 0.30), Shank, and
//! Codama → generated `Schema` + `Codecs` + `Layout`s for `solana_observe`.
//!
//! This is sugar: it writes Schema from existing arms (`one_of`, `nested`,
//! `when`, declared geometry) and adds no Invariant kind and no checker.
//! Generated Schema is never hand-edited; hand rules are added on top.
//!
//! | Entry point | Output |
//! |---|---|
//! | `account_spec(idl, "Escrow")` | `AccountSpec`: discriminator + fields, both cameras |
//! | `instruction_spec(idl, "take")` | `InstructionSpec`: `data.*`, signer / writable rules, relations, PDAs |
//! | `event_spec(idl, "Taken")` | `EventSpec`: discriminator + fields |
//! | `account_schema(idl, "Vault")` | `(Schema, Codecs)` for the fixed camera only |
//!
//! Generated invariants:
//! - `discriminator ∈ {hex}` (listed, or legacy `sha256("account:<Name>")[..8]`);
//! - a unit enum's byte ∈ its variant indices (`"0"`, `"1"`, …);
//! - `nested(<Type>)` on a struct field (walks the packed `Fact::Record`);
//! - instruction: `data.discriminator ∈ {hex}`, and per account
//!   `when(data.discriminator == hex, nested({ is_signer ∈ {"true"}, is_writable ∈ {"true"} }))`.
//!
//! Layout (Borsh): `discriminator` (8 bytes) then struct fields in order. The
//! fixed prefix is declared geometry (`Field::wire`); the first field whose
//! width depends on the data stops it (`wire: None`, `schema.width = None`).
//! Bytemuck: `#[repr(C)]` offsets after the 8-byte discriminator.

use std::fmt;

use conformance_lang::{eq_field, nested, one_of, pred_eq, when, GhostNs, Schema};
use serde_json::Value;
use solana_observe::{account_field, path_field, Codec, Codecs, Layout};

mod anchor;
mod codama;
mod ty;

pub use ty::Serialization;

use anchor::{Anchor, ItemDef};
use ty::{body, Body};

const DISCRIMINATOR_LEN: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdlError {
    /// No `accounts[]` entry with this name.
    MissingAccount(String),
    /// `discriminator` is not 8 bytes (or missing in a 0.30+ IDL).
    BadDiscriminator(String),
    /// No `types[]` entry with this name.
    MissingType(String),
    /// The type is not `{ kind: "struct", fields: [{ name, type }] }`.
    NotStruct(String),
    /// No `instructions[]` entry with this name.
    MissingInstruction(String),
    /// No `events[]` entry with this name.
    MissingEvent(String),
    /// The dialect cannot express this item (e.g. Shank instructions, Codama events).
    Unsupported(String),
}

impl fmt::Display for IdlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IdlError::MissingAccount(n) => write!(f, "IDL has no account `{n}`"),
            IdlError::BadDiscriminator(n) => write!(f, "`{n}` discriminator is not 8 bytes"),
            IdlError::MissingType(n) => write!(f, "IDL has no type `{n}`"),
            IdlError::NotStruct(n) => write!(f, "type `{n}` is not a struct with named fields"),
            IdlError::MissingInstruction(n) => write!(f, "IDL has no instruction `{n}`"),
            IdlError::MissingEvent(n) => write!(f, "IDL has no event `{n}`"),
            IdlError::Unsupported(what) => write!(f, "unsupported: {what}"),
        }
    }
}

impl std::error::Error for IdlError {}

/// One account's data, for either camera.
///
/// - `schema.width.is_some()` → every field is seated: `observe_account(schema, codecs, bytes)`.
/// - otherwise → `observe_packed(codecs, layouts, bytes)` (Borsh).
///
/// `layouts` holds every top-level field in order (fixed ones as
/// `Layout::Fixed(n)`), stopping only at an unsupported type. Bytemuck
/// accounts are always fixed width and `layouts` is empty: `observe_packed`
/// reads Borsh, which has no padding.
#[derive(Debug, Clone)]
pub struct AccountSpec {
    pub schema: Schema,
    pub codecs: Codecs,
    pub layouts: Vec<(String, Layout)>,
    pub serialization: Serialization,
}

/// An event's data (`emit!` payload): discriminator then Borsh fields.
#[derive(Debug, Clone)]
pub struct EventSpec {
    pub schema: Schema,
    pub codecs: Codecs,
    pub layouts: Vec<(String, Layout)>,
}

/// `has_one`: `accounts.<account>.<field> == accounts.<field>.pubkey`.
/// Checked: `instruction_spec` writes it as `eq_field`, gated by the
/// instruction's tag like every account rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relation {
    pub account: String,
    pub field: String,
}

/// A PDA account and its seeds, each the raw IDL seed JSON. Checked when the
/// seeds are `const` / `account`: `observe_pdas` writes the derived address
/// as a ghost — `pda_ns(pda).key("address")` — and the generated rule holds
/// `accounts.<account>.pubkey` equal to it. The namespace is derived from
/// this spec, so the step and the rule name the same place by construction,
/// and no message field can collide with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdaSpec {
    pub account: String,
    pub seeds: Vec<String>,
}

/// One instruction, for `observe_instruction(data_codecs, data_layouts, ix, account_names, …)`.
#[derive(Debug, Clone)]
pub struct InstructionSpec {
    pub schema: Schema,
    pub data_codecs: Codecs,
    pub data_layouts: Vec<(String, Layout)>,
    /// IDL order; composite groups flattened as `group.inner`.
    pub account_names: Vec<String>,
    pub relations: Vec<Relation>,
    pub pdas: Vec<PdaSpec>,
}

/// Schema + codecs + layouts for `account_name`'s data.
pub fn account_spec(idl: &Value, account_name: &str) -> Result<AccountSpec, IdlError> {
    let def = if codama::is_root(idl) {
        codama::account(idl, account_name)?
    } else {
        Anchor::new(idl).account(account_name)?
    };
    let (schema, codecs, layouts) = item(account_name, &def);
    Ok(AccountSpec {
        schema,
        codecs,
        layouts,
        serialization: def.serialization,
    })
}

/// Schema + codecs + layouts for `event_name`'s payload.
pub fn event_spec(idl: &Value, event_name: &str) -> Result<EventSpec, IdlError> {
    if codama::is_root(idl) {
        return Err(IdlError::Unsupported(format!(
            "Codama event `{event_name}`"
        )));
    }
    let def = Anchor::new(idl).event(event_name)?;
    let (schema, codecs, layouts) = item(event_name, &def);
    Ok(EventSpec {
        schema,
        codecs,
        layouts,
    })
}

/// Schema for the fixed camera (`observe_account`) and the codecs of the
/// fields it seats. Thin wrapper over `account_spec`.
pub fn account_schema(idl: &Value, account_name: &str) -> Result<(Schema, Codecs), IdlError> {
    let AccountSpec {
        schema, mut codecs, ..
    } = account_spec(idl, account_name)?;
    codecs.0.retain(|key, _| {
        schema
            .fields
            .iter()
            .any(|f| f.wire.is_some() && f.name == *key)
    });
    Ok((schema, codecs))
}

/// Discriminator (when the item has one) at byte 0, then the body.
fn item(name: &str, def: &ItemDef) -> (Schema, Codecs, Vec<(String, Layout)>) {
    let start = def.discriminator.as_ref().map_or(0, Vec::len);
    let Body {
        fields: body_fields,
        mut codecs,
        layouts: body_layouts,
        width,
    } = body(def.serialization, "", start, &def.fields, true);
    let mut fields = Vec::new();
    let mut layouts = Vec::new();
    if let Some(bytes) = &def.discriminator {
        fields.push(account_field(
            "discriminator",
            0,
            start,
            vec![one_of(&[&hex::encode(bytes)])],
        ));
        codecs.0.insert("discriminator".into(), Codec::Bytes);
        if def.serialization == Serialization::Borsh {
            layouts.push(("discriminator".to_string(), Layout::Fixed(start)));
        }
    }
    fields.extend(body_fields);
    layouts.extend(body_layouts);
    let schema = Schema {
        name: name.into(),
        width,
        fields,
        rewrites: vec![],
        rest: None,
    };
    (schema, codecs, layouts)
}

/// Schema + data codecs / layouts + account names for one Anchor instruction.
///
/// `data.discriminator ∈ {hex}`; args are Borsh after byte 8 (`data.<arg>`,
/// read by the packed camera only, so structs are not flattened). Each
/// signer / writable account `accounts.<name>` gets
/// `when(data.discriminator == hex, nested(<ix>.<name> { is_signer ∈ {"true"}, is_writable ∈ {"true"} }))`.
/// Optional accounts get no rule (Anchor passes the program id in their slot).
pub fn instruction_spec(idl: &Value, instruction_name: &str) -> Result<InstructionSpec, IdlError> {
    if codama::is_root(idl) {
        return Err(IdlError::Unsupported(format!(
            "Codama instruction `{instruction_name}`"
        )));
    }
    let def = Anchor::new(idl).instruction(instruction_name)?;
    let hex = hex::encode(&def.discriminator);
    let Body {
        fields: args,
        mut codecs,
        layouts: arg_layouts,
        width,
    } = body(
        Serialization::Borsh,
        "data.",
        DISCRIMINATOR_LEN,
        &def.args,
        false,
    );

    let mut fields = vec![account_field(
        "data.discriminator",
        0,
        DISCRIMINATOR_LEN,
        vec![one_of(&[&hex])],
    )];
    fields.extend(args);
    codecs.0.insert("discriminator".into(), Codec::Bytes);
    let mut data_layouts = vec![(
        "discriminator".to_string(),
        Layout::Fixed(DISCRIMINATOR_LEN),
    )];
    data_layouts.extend(arg_layouts);

    for account in def.accounts.iter().filter(|a| !a.optional) {
        let meta: Vec<_> = [
            ("is_signer", account.signer),
            ("is_writable", account.writable),
        ]
        .into_iter()
        .filter(|(_, required)| *required)
        .map(|(key, _)| path_field(key, vec![one_of(&["true"])]))
        .collect();
        if meta.is_empty() {
            continue;
        }
        let rule = Schema {
            name: format!("{instruction_name}.{}", account.name),
            width: None,
            fields: meta,
            rewrites: vec![],
            rest: None,
        };
        fields.push(path_field(
            &format!("accounts.{}", account.name),
            vec![when(pred_eq("data.discriminator", &hex), nested(rule))],
        ));
    }

    // PDA: the account's address equals the one its seeds derive. The ghost
    // is written by `observe_pdas` under its writer-derived namespace;
    // without that step the rule is open, never a guess.
    for pda in &def.pdas {
        fields.push(path_field(
            &format!("accounts.{}.pubkey", pda.account),
            vec![when(
                pred_eq("data.discriminator", &hex),
                eq_field(&pda_ns(pda).key("address")),
            )],
        ));
    }

    // `has_one`: the holder's stored field equals the named account's
    // address. The holder's photo may not be attached — then the left side
    // is unobserved and the rule is Undecidable, never a guess.
    for relation in &def.relations {
        fields.push(path_field(
            &format!("accounts.{}.{}", relation.account, relation.field),
            vec![when(
                pred_eq("data.discriminator", &hex),
                eq_field(&format!("accounts.{}.pubkey", relation.field)),
            )],
        ));
    }

    Ok(InstructionSpec {
        schema: Schema {
            name: instruction_name.into(),
            width,
            fields,
            rewrites: vec![],
            rest: None,
        },
        data_codecs: codecs,
        data_layouts,
        account_names: def.accounts.into_iter().map(|a| a.name).collect(),
        relations: def.relations,
        pdas: def.pdas,
    })
}

/// `mintA` / `MintA` → `mint_a`; snake_case stays.
pub(crate) fn snake_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for (i, c) in s.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 && !out.ends_with('_') {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// `escrow` / `tokenAccount` / `token_account` → `Escrow` / `TokenAccount`.
pub(crate) fn pascal_case(s: &str) -> String {
    s.split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(|c| c.to_ascii_uppercase().to_string() + chars.as_str())
                .unwrap_or_default()
        })
        .collect()
}

/// The namespace of the PDA step, for one `PdaSpec`: derived from the step's
/// contract — "the PDA derivation for this account" — so the writer and the
/// generated rule name the same place by construction, and nothing else can.
/// The seeds are *not* in the descriptor: two IDL dialects spell the same
/// seeds differently, and one meaning is one name.
pub fn pda_ns(pda: &PdaSpec) -> GhostNs {
    GhostNs::derive(&format!("solana:pda account={}", pda.account))
}



/// The Observe step for PDAs: photo in, photo out. For each `PdaSpec` whose
/// seeds are all readable from the photo — `const` bytes, or an `account`
/// path whose `accounts.<path>.pubkey` is Known — write the derived address
/// as the ghost `pda_ns(pda).key("address")`. A seed the step cannot read
/// leaves the ghost unwritten: the rule stays open, never a guess.
pub fn observe_pdas(spec: &InstructionSpec, ctx: conformance_lang::ValueCtx) -> conformance_lang::ValueCtx {
    use conformance_lang::{Atom, Partial, Slot};
    let program_id = match ctx.read("program_id") {
        Slot::Present(Partial::Scalar(Atom::Str(b58))) => bs58::decode(b58).into_vec().ok(),
        _ => None,
    };
    let Some(program_id) = program_id.filter(|v| v.len() == 32) else {
        return ctx;
    };
    let mut ctx = ctx;
    'pda: for pda in &spec.pdas {
        let mut seeds: Vec<Vec<u8>> = Vec::new();
        for raw in &pda.seeds {
            let Ok(seed) = serde_json::from_str::<serde_json::Value>(raw) else {
                continue 'pda;
            };
            match seed["kind"].as_str() {
                Some("const") => {
                    let Some(bytes) = seed["value"]
                        .as_array()
                        .and_then(|xs| xs.iter().map(|x| x.as_u64().map(|b| b as u8)).collect::<Option<Vec<u8>>>())
                    else {
                        continue 'pda;
                    };
                    seeds.push(bytes);
                }
                Some("account") => {
                    let Some(path) = seed["path"].as_str() else { continue 'pda };
                    let key = format!("accounts.{path}");
                    let Slot::Present(Partial::Object(m)) = ctx.read(&key) else {
                        continue 'pda;
                    };
                    let Slot::Present(Partial::Scalar(Atom::Str(b58))) = m.read("pubkey") else {
                        continue 'pda;
                    };
                    let Ok(bytes) = bs58::decode(b58).into_vec() else { continue 'pda };
                    if bytes.len() != 32 {
                        continue 'pda;
                    }
                    seeds.push(bytes);
                }
                _ => continue 'pda,
            }
        }
        let seed_slices: Vec<&[u8]> = seeds.iter().map(Vec::as_slice).collect();
        if let Some(address) = find_program_address(&seed_slices, &program_id) {
            ctx = ctx.ghost(
                &pda_ns(pda),
                "address",
                conformance_lang::Fact::Lit(bs58::encode(address).into_string()),
            );
        }
    }
    ctx
}

/// `find_program_address`: the highest bump in 255..=0 whose hash falls off
/// the ed25519 curve. The algorithm is Solana's own: sha256 of the seeds,
/// the bump, the program id, and the literal domain separator.
pub fn find_program_address(seeds: &[&[u8]], program_id: &[u8]) -> Option<[u8; 32]> {
    use sha2::{Digest, Sha256};
    for bump in (0..=255u8).rev() {
        let mut hasher = Sha256::new();
        for seed in seeds {
            hasher.update(seed);
        }
        hasher.update([bump]);
        hasher.update(program_id);
        hasher.update(b"ProgramDerivedAddress");
        let hash: [u8; 32] = hasher.finalize().into();
        let on_curve = curve25519_dalek::edwards::CompressedEdwardsY(hash)
            .decompress()
            .is_some();
        if !on_curve {
            return Some(hash);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_map_back_to_rust() {
        assert_eq!(snake_case("mintA"), "mint_a");
        assert_eq!(snake_case("feeBps"), "fee_bps");
        assert_eq!(snake_case("fee_bps"), "fee_bps");
        assert_eq!(snake_case("initializeEscrow"), "initialize_escrow");
        assert_eq!(pascal_case("escrow"), "Escrow");
        assert_eq!(pascal_case("tokenAccount"), "TokenAccount");
        assert_eq!(pascal_case("token_account"), "TokenAccount");
    }

    /// Anchor's rule, checked against the Vault fixture's listed bytes.
    #[test]
    fn sighash_matches_listed_discriminators() {
        assert_eq!(
            anchor::sighash("account", "Vault"),
            [211, 8, 232, 43, 2, 152, 117, 119]
        );
        assert_eq!(
            anchor::sighash("global", "deposit"),
            [242, 35, 198, 137, 82, 225, 242, 182]
        );
    }
}
