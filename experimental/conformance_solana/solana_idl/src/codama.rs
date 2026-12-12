//! Codama root node JSON → `Ty` (accounts only).
//!
//! Codama camelCases every name; the program's Rust names are snake_case
//! fields and PascalCase types / accounts / variants, so this frontend maps
//! them back (`mintA` → `mint_a`, `escrow` → `Escrow`). Any node kind not
//! listed in `ty` is `Ty::Unsupported`: that field is unobserved and the
//! layouts stop there.

use serde_json::Value;

use crate::anchor::ItemDef;
use crate::ty::{scalar, Serialization, Ty};
use crate::{pascal_case, snake_case, IdlError};

const MAX_DEPTH: usize = 8;

pub(crate) fn is_root(idl: &Value) -> bool {
    idl["kind"] == "rootNode"
}

fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

/// `accountNode` whose PascalCase name is `name`.
///
/// Discriminator, at offset 0 only:
/// - `fieldDiscriminatorNode { name }` naming the first data field (fixed
///   bytes) whose `defaultValue` is a `bytesValueNode` → that field becomes
///   the Schema's `discriminator`;
/// - `constantDiscriminatorNode { constant: { value: bytesValueNode } }` →
///   a `discriminator` of that many bytes before the data;
/// - none (native / Shank-style programs) → no discriminator, data at byte 0.
pub(crate) fn account(root: &Value, name: &str) -> Result<ItemDef, IdlError> {
    let program = &root["program"];
    let node = items(&program["accounts"])
        .find(|a| a["name"].as_str().is_some_and(|n| pascal_case(n) == name))
        .ok_or_else(|| IdlError::MissingAccount(name.into()))?;
    let data = &node["data"];
    if data["kind"] != "structTypeNode" {
        return Err(IdlError::NotStruct(name.into()));
    }
    let codama = Codama { program };
    let raw: Vec<&Value> = items(&data["fields"]).collect();
    let mut fields: Vec<(String, Ty)> = raw
        .iter()
        .map(|f| {
            codama
                .field(f, 0)
                .unwrap_or_else(|| (String::new(), Ty::Unsupported))
        })
        .collect();

    let mut discriminator = None;
    for d in items(&node["discriminators"]).filter(|d| d["offset"].as_u64().unwrap_or(0) == 0) {
        match d["kind"].as_str() {
            Some("fieldDiscriminatorNode") => {
                let Some(first) = raw.first().filter(|f| f["name"] == d["name"]) else {
                    continue;
                };
                let bytes = bytes_value(&first["defaultValue"]);
                if let (Some(bytes), Some((_, Ty::Array(_, n)))) = (bytes, fields.first()) {
                    if *n == bytes.len() {
                        discriminator = Some(bytes);
                        fields.remove(0);
                        break;
                    }
                }
            }
            Some("constantDiscriminatorNode") => {
                if let Some(bytes) = bytes_value(&d["constant"]["value"]) {
                    discriminator = Some(bytes);
                    break;
                }
            }
            _ => {}
        }
    }
    Ok(ItemDef {
        discriminator,
        fields,
        serialization: Serialization::Borsh,
    })
}

/// `bytesValueNode` in `base16`, `base58` or `utf8`. `base64` is not read.
fn bytes_value(v: &Value) -> Option<Vec<u8>> {
    if v["kind"] != "bytesValueNode" {
        return None;
    }
    let data = v["data"].as_str()?;
    match v["encoding"].as_str()? {
        "base16" => hex::decode(data).ok(),
        "base58" => bs58::decode(data).into_vec().ok(),
        "utf8" => Some(data.as_bytes().to_vec()),
        _ => None,
    }
}

/// `numberTypeNode` of `format`, little-endian.
fn is_number(v: &Value, format: &str) -> bool {
    v["kind"] == "numberTypeNode"
        && v["format"] == format
        && v["endian"].as_str().unwrap_or("le") == "le"
}

/// A missing prefix / size node is Codama's default (`u8` tag, `u8` bool).
fn is_u8_or_default(v: &Value) -> bool {
    v.is_null() || is_number(v, "u8")
}

struct Codama<'a> {
    program: &'a Value,
}

impl Codama<'_> {
    fn ty(&self, node: &Value, depth: usize) -> Ty {
        if depth >= MAX_DEPTH {
            return Ty::Unsupported;
        }
        let depth = depth + 1;
        match node["kind"].as_str() {
            Some("numberTypeNode") if node["endian"].as_str().unwrap_or("le") == "le" => {
                node["format"].as_str().map_or(Ty::Unsupported, scalar)
            }
            Some("publicKeyTypeNode") => scalar("pubkey"),
            Some("booleanTypeNode") if is_u8_or_default(&node["size"]) => scalar("bool"),
            Some("fixedSizeTypeNode") if node["type"]["kind"] == "bytesTypeNode" => {
                match node["size"].as_u64().and_then(|n| usize::try_from(n).ok()) {
                    Some(n) => Ty::Array(Box::new(scalar("u8")), n),
                    None => Ty::Unsupported,
                }
            }
            Some("sizePrefixTypeNode") if is_number(&node["prefix"], "u32") => {
                match node["type"]["kind"].as_str() {
                    Some("stringTypeNode")
                        if node["type"]["encoding"].as_str().unwrap_or("utf8") == "utf8" =>
                    {
                        Ty::String
                    }
                    Some("bytesTypeNode") => Ty::Vec(Box::new(scalar("u8"))),
                    _ => Ty::Unsupported,
                }
            }
            Some("optionTypeNode")
                if is_u8_or_default(&node["prefix"]) && node["fixed"] != true =>
            {
                Ty::Option(Box::new(self.ty(&node["item"], depth)))
            }
            Some("arrayTypeNode") => {
                let item = Box::new(self.ty(&node["item"], depth));
                let count = &node["count"];
                match count["kind"].as_str() {
                    Some("fixedCountNode") => match count["value"]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                    {
                        Some(n) => Ty::Array(item, n),
                        None => Ty::Unsupported,
                    },
                    Some("prefixedCountNode") if is_number(&count["prefix"], "u32") => {
                        Ty::Vec(item)
                    }
                    _ => Ty::Unsupported,
                }
            }
            Some("structTypeNode") => match self.struct_fields(node, depth) {
                Some(fields) => Ty::Struct {
                    name: String::new(),
                    fields,
                },
                None => Ty::Unsupported,
            },
            Some("enumTypeNode") if is_u8_or_default(&node["size"]) => {
                let variants = items(&node["variants"])
                    .map(|v| {
                        let fields = match v["kind"].as_str()? {
                            "enumEmptyVariantTypeNode" => Vec::new(),
                            "enumStructVariantTypeNode" => {
                                self.struct_fields(&v["struct"], depth)?
                            }
                            "enumTupleVariantTypeNode" if v["tuple"]["kind"] == "tupleTypeNode" => {
                                items(&v["tuple"]["items"])
                                    .enumerate()
                                    .map(|(i, t)| (i.to_string(), self.ty(t, depth)))
                                    .collect()
                            }
                            _ => return None,
                        };
                        Some((pascal_case(v["name"].as_str()?), fields))
                    })
                    .collect::<Option<Vec<_>>>();
                variants.map_or(Ty::Unsupported, Ty::Enum)
            }
            Some("definedTypeLinkNode") => {
                let Some(link) = node["name"].as_str() else {
                    return Ty::Unsupported;
                };
                let Some(def) = items(&self.program["definedTypes"]).find(|d| d["name"] == link)
                else {
                    return Ty::Unsupported;
                };
                match self.ty(&def["type"], depth) {
                    Ty::Struct { fields, .. } => Ty::Struct {
                        name: pascal_case(link),
                        fields,
                    },
                    other => other,
                }
            }
            _ => Ty::Unsupported,
        }
    }

    fn struct_fields(&self, node: &Value, depth: usize) -> Option<Vec<(String, Ty)>> {
        if node["kind"] != "structTypeNode" {
            return None;
        }
        items(&node["fields"])
            .map(|f| self.field(f, depth))
            .collect()
    }

    /// `structFieldTypeNode` → (snake_case name, type). An inline struct is
    /// named after its field (`config` → `Config`).
    fn field(&self, f: &Value, depth: usize) -> Option<(String, Ty)> {
        let raw = f["name"].as_str()?;
        let ty = match self.ty(&f["type"], depth) {
            Ty::Struct { name, fields } if name.is_empty() => Ty::Struct {
                name: pascal_case(raw),
                fields,
            },
            other => other,
        };
        Some((snake_case(raw), ty))
    }
}
