//! Anchor IDL JSON → `Ty`: 0.30+ (`address` / `metadata.spec`), legacy
//! (< 0.30: inline account `type`, `publicKey`, `{"defined": "X"}`,
//! camelCase names, no discriminators in the file), and Shank (legacy shape,
//! `metadata.origin: "shank"`, no discriminator).

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::ty::{scalar, Serialization, Ty};
use crate::{snake_case, IdlError, PdaSpec, Relation, DISCRIMINATOR_LEN};

/// Recursion bound for `defined` types (a type naming itself stops here).
const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    Anchor30,
    AnchorLegacy,
    Shank,
}

pub(crate) fn dialect(idl: &Value) -> Dialect {
    if idl["metadata"]["origin"] == "shank" {
        Dialect::Shank
    } else if idl["address"].is_string() || idl["metadata"]["spec"].is_string() {
        Dialect::Anchor30
    } else {
        Dialect::AnchorLegacy
    }
}

/// Discriminator bytes, a field list, and how the fields are laid out.
pub(crate) struct ItemDef {
    pub discriminator: Option<Vec<u8>>,
    pub fields: Vec<(String, Ty)>,
    pub serialization: Serialization,
}

pub(crate) struct InstrDef {
    pub discriminator: Vec<u8>,
    pub args: Vec<(String, Ty)>,
    pub accounts: Vec<InstrAccount>,
    pub relations: Vec<Relation>,
    pub pdas: Vec<PdaSpec>,
}

pub(crate) struct InstrAccount {
    /// `group.inner` for composite account groups.
    pub name: String,
    pub signer: bool,
    pub writable: bool,
    pub optional: bool,
}

pub(crate) struct Anchor<'a> {
    idl: &'a Value,
    dialect: Dialect,
}

/// `sha256("<namespace>:<name>")[..8]`, Anchor's discriminator rule.
pub(crate) fn sighash(namespace: &str, name: &str) -> Vec<u8> {
    Sha256::digest(format!("{namespace}:{name}").as_bytes())[..DISCRIMINATOR_LEN].to_vec()
}

impl<'a> Anchor<'a> {
    pub fn new(idl: &'a Value) -> Self {
        Self {
            idl,
            dialect: dialect(idl),
        }
    }

    /// Legacy / Shank write field, arg and account names in camelCase; the
    /// program's Rust names (and 0.30+) are snake_case.
    fn name(&self, raw: &str) -> String {
        match self.dialect {
            Dialect::Anchor30 => raw.into(),
            Dialect::AnchorLegacy | Dialect::Shank => snake_case(raw),
        }
    }

    fn section(&self, section: &str) -> impl Iterator<Item = &'a Value> {
        self.idl[section].as_array().into_iter().flatten()
    }

    fn named(&self, section: &str, name: &str) -> Option<&'a Value> {
        self.section(section).find(|x| x["name"] == name)
    }

    /// The listed discriminator, else (legacy) `sha256("<namespace>:<name>")[..8]`,
    /// else (Shank) none.
    fn discriminator(
        &self,
        entry: &Value,
        namespace: &str,
        hashed_name: &str,
        bad: impl Fn() -> IdlError,
    ) -> Result<Option<Vec<u8>>, IdlError> {
        if let Some(list) = entry.get("discriminator") {
            let bytes = list
                .as_array()
                .ok_or_else(&bad)?
                .iter()
                .map(|b| b.as_u64().and_then(|b| u8::try_from(b).ok()))
                .collect::<Option<Vec<u8>>>()
                .ok_or_else(&bad)?;
            return if bytes.len() == DISCRIMINATOR_LEN {
                Ok(Some(bytes))
            } else {
                Err(bad())
            };
        }
        match self.dialect {
            Dialect::Anchor30 => Err(bad()),
            Dialect::AnchorLegacy => Ok(Some(sighash(namespace, hashed_name))),
            Dialect::Shank => Ok(None),
        }
    }

    pub fn account(&self, name: &str) -> Result<ItemDef, IdlError> {
        let entry = self
            .named("accounts", name)
            .ok_or_else(|| IdlError::MissingAccount(name.into()))?;
        let discriminator = self.discriminator(entry, "account", name, || {
            IdlError::BadDiscriminator(name.into())
        })?;
        // Legacy / Shank carry the struct inline; 0.30+ in `types[]`.
        let def = match entry.get("type") {
            Some(ty) if ty.is_object() => entry,
            _ => self
                .named("types", name)
                .ok_or_else(|| IdlError::MissingType(name.into()))?,
        };
        let fields = self
            .named_fields(&def["type"], 0)
            .ok_or_else(|| IdlError::NotStruct(name.into()))?;
        let marker = entry["serialization"]
            .as_str()
            .or(def["serialization"].as_str());
        let (serialization, fields) = match marker {
            None | Some("borsh") => (Serialization::Borsh, fields),
            Some("bytemuck" | "bytemuckunsafe") => (Serialization::Bytemuck, fields),
            // `custom` (or anything else): the layout is the program's own;
            // only the discriminator is read.
            Some(_) => (
                Serialization::Borsh,
                fields
                    .into_iter()
                    .map(|(n, _)| (n, Ty::Unsupported))
                    .collect(),
            ),
        };
        Ok(ItemDef {
            discriminator,
            fields,
            serialization,
        })
    }

    pub fn event(&self, name: &str) -> Result<ItemDef, IdlError> {
        if self.dialect == Dialect::Shank {
            return Err(IdlError::MissingEvent(name.into()));
        }
        let entry = self
            .named("events", name)
            .ok_or_else(|| IdlError::MissingEvent(name.into()))?;
        let discriminator = self.discriminator(entry, "event", name, || {
            IdlError::BadDiscriminator(name.into())
        })?;
        // Legacy: inline `fields` (with `index`); 0.30+: struct in `types[]`.
        let fields = match entry.get("fields") {
            Some(fields) => self.fields(fields, 0),
            None => self
                .named("types", name)
                .ok_or_else(|| IdlError::MissingType(name.into()))
                .map(|def| self.named_fields(&def["type"], 0))?,
        }
        .ok_or_else(|| IdlError::NotStruct(name.into()))?;
        Ok(ItemDef {
            discriminator,
            fields,
            serialization: Serialization::Borsh,
        })
    }

    pub fn instruction(&self, name: &str) -> Result<InstrDef, IdlError> {
        if self.dialect == Dialect::Shank {
            return Err(IdlError::Unsupported(format!(
                "Shank instruction `{name}`: 1-byte discriminant, not an Anchor sighash"
            )));
        }
        let snake = snake_case(name);
        let entry = self
            .section("instructions")
            .find(|x| x["name"].as_str().is_some_and(|n| snake_case(n) == snake))
            .ok_or_else(|| IdlError::MissingInstruction(name.into()))?;
        let discriminator = self
            .discriminator(entry, "global", &snake, || {
                IdlError::BadDiscriminator(name.into())
            })?
            .ok_or_else(|| IdlError::BadDiscriminator(name.into()))?;
        let args = self
            .fields(&entry["args"], 0)
            .ok_or_else(|| IdlError::NotStruct(name.into()))?;
        let mut def = InstrDef {
            discriminator,
            args,
            accounts: Vec::new(),
            relations: Vec::new(),
            pdas: Vec::new(),
        };
        self.instruction_accounts(&entry["accounts"], "", &mut def);
        Ok(def)
    }

    /// Flatten account items (groups become `group.inner`) in IDL order.
    fn instruction_accounts(&self, items: &Value, prefix: &str, def: &mut InstrDef) {
        for item in items.as_array().into_iter().flatten() {
            let Some(raw) = item["name"].as_str() else {
                continue;
            };
            let name = format!("{prefix}{}", self.name(raw));
            if let Some(group) = item.get("accounts") {
                self.instruction_accounts(group, &format!("{name}."), def);
                continue;
            }
            let flag = |new: &str, legacy: &str| item[new] == true || item[legacy] == true;
            def.accounts.push(InstrAccount {
                name: name.clone(),
                signer: flag("signer", "isSigner"),
                writable: flag("writable", "isMut"),
                optional: flag("optional", "isOptional"),
            });
            // 0.30+ lists a relation on the target: `maker.relations = ["escrow"]`
            // is `has_one = maker` on `escrow`, i.e. `escrow.maker == maker`.
            if self.dialect == Dialect::Anchor30 {
                for holder in item["relations"].as_array().into_iter().flatten() {
                    if let Some(holder) = holder.as_str() {
                        def.relations.push(Relation {
                            account: format!("{prefix}{holder}"),
                            field: self.name(raw),
                        });
                    }
                }
            }
            if let Some(seeds) = item["pda"]["seeds"].as_array() {
                def.pdas.push(PdaSpec {
                    account: name,
                    seeds: seeds.iter().map(Value::to_string).collect(),
                });
            }
        }
    }

    /// `{ kind: "struct", fields: [{ name, type }] }` with named fields.
    fn named_fields(&self, def: &Value, depth: usize) -> Option<Vec<(String, Ty)>> {
        if def["kind"] != "struct" {
            return None;
        }
        let fields = def.get("fields")?.as_array()?;
        if !fields
            .iter()
            .all(|f| f.get("name").is_some() && f.get("type").is_some())
        {
            return None;
        }
        self.fields(&def["fields"], depth)
    }

    /// Named fields `[{ name, type }]`, or tuple fields `[type, …]` named
    /// "0", "1", …; absent = no fields.
    fn fields(&self, fields: &Value, depth: usize) -> Option<Vec<(String, Ty)>> {
        let Some(list) = fields.as_array() else {
            return fields.is_null().then(Vec::new);
        };
        Some(
            list.iter()
                .enumerate()
                .map(|(i, f)| match (f["name"].as_str(), f.get("type")) {
                    (Some(name), Some(ty)) => (self.name(name), self.ty(ty, depth)),
                    _ => (i.to_string(), self.ty(f, depth)),
                })
                .collect(),
        )
    }

    fn ty(&self, ty: &Value, depth: usize) -> Ty {
        if let Some(name) = ty.as_str() {
            return match name {
                "publicKey" => scalar("pubkey"),
                "string" => Ty::String,
                "bytes" => Ty::Vec(Box::new(scalar("u8"))),
                other => scalar(other),
            };
        }
        if let Some(inner) = ty.get("option") {
            return Ty::Option(Box::new(self.ty(inner, depth)));
        }
        if let Some(inner) = ty.get("vec") {
            return Ty::Vec(Box::new(self.ty(inner, depth)));
        }
        if let Some([elem, n]) = ty.get("array").and_then(Value::as_array).map(Vec::as_slice) {
            return match n.as_u64().and_then(|n| usize::try_from(n).ok()) {
                Some(n) => Ty::Array(Box::new(self.ty(elem, depth)), n),
                None => Ty::Unsupported,
            };
        }
        match ty.get("defined") {
            Some(Value::String(name)) => self.defined(name, depth),
            Some(d)
                if d.get("generics")
                    .and_then(Value::as_array)
                    .is_some_and(|g| !g.is_empty()) =>
            {
                Ty::Unsupported
            }
            Some(d) => d["name"]
                .as_str()
                .map_or(Ty::Unsupported, |n| self.defined(n, depth)),
            None => Ty::Unsupported,
        }
    }

    fn defined(&self, name: &str, depth: usize) -> Ty {
        let Some(def) = self.named("types", name) else {
            return Ty::Unsupported;
        };
        let has_generics = def["generics"].as_array().is_some_and(|g| !g.is_empty());
        if depth >= MAX_DEPTH || has_generics {
            return Ty::Unsupported;
        }
        let body = &def["type"];
        let depth = depth + 1;
        match body["kind"].as_str() {
            Some("struct") => match self.fields(&body["fields"], depth) {
                Some(fields) => Ty::Struct {
                    name: name.into(),
                    fields,
                },
                None => Ty::Unsupported,
            },
            Some("enum") => body["variants"]
                .as_array()
                .and_then(|vs| {
                    vs.iter()
                        .map(|v| {
                            Some((
                                v["name"].as_str()?.to_string(),
                                self.fields(&v["fields"], depth)?,
                            ))
                        })
                        .collect::<Option<Vec<_>>>()
                })
                .map_or(Ty::Unsupported, Ty::Enum),
            _ => Ty::Unsupported,
        }
    }
}
