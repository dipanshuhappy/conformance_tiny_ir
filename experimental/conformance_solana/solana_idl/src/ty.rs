//! One IDL type, dialect-free, and the Schema / Codecs / Layouts it writes.
//!
//! Every dialect (Anchor 0.30+, legacy Anchor, Shank, Codama) parses into
//! `Ty`; only this module writes Schema. It composes existing arms only:
//! `one_of` (unit enum indices), `nested` (struct), declared geometry
//! (`account_field`). No new Invariant kind.

use conformance_lang::{nested, one_of, Field, Invariant, Locator, Schema};
use solana_observe::{
    account_field, path_field, repr_c_offsets, repr_c_width, Codec, Codecs, Layout,
};

/// How the account's data is laid out after the discriminator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Serialization {
    /// Fields back to back; extents of `option` / `vec` / `string` / data enums come from the data.
    Borsh,
    /// `#[repr(C)]` zero-copy: aligned offsets, padding holes, always fixed width.
    Bytemuck,
}

/// An IDL type.
#[derive(Debug, Clone)]
pub(crate) enum Ty {
    /// Fixed scalar: Borsh size, `#[repr(C)]` alignment, codec.
    Scalar {
        size: usize,
        align: usize,
        codec: Codec,
    },
    /// `[T; n]`.
    Array(Box<Ty>, usize),
    /// Borsh `Option<T>` (1-byte tag).
    Option(Box<Ty>),
    /// Borsh `Vec<T>` (`u32` count); `bytes` is `Vec<u8>`.
    Vec(Box<Ty>),
    /// Borsh `String` (`u32` byte length).
    String,
    /// Named fields in order (tuple structs name them "0", "1", …).
    Struct {
        name: String,
        fields: Vec<(String, Ty)>,
    },
    /// Variants in index order; a unit variant has no fields.
    Enum(Vec<(String, Vec<(String, Ty)>)>),
    /// A type this frontend does not read: the field is unobserved and the
    /// layouts stop there. Never an error that hides the other fields.
    Unsupported,
}

/// Scalar by its Anchor / Codama name. `u128` / `i128` align 8 (the SBF target).
pub(crate) fn scalar(name: &str) -> Ty {
    let (size, align, codec) = match name {
        "u8" => (1, 1, Codec::U8),
        "i8" => (1, 1, Codec::I8),
        "bool" => (1, 1, Codec::Bool),
        "u16" => (2, 2, Codec::U16Le),
        "i16" => (2, 2, Codec::I16Le),
        "u32" => (4, 4, Codec::U32Le),
        "i32" => (4, 4, Codec::I32Le),
        "f32" => (4, 4, Codec::F32Le),
        "u64" => (8, 8, Codec::U64Le),
        "i64" => (8, 8, Codec::I64Le),
        "f64" => (8, 8, Codec::F64Le),
        "u128" => (16, 8, Codec::U128Le),
        "i128" => (16, 8, Codec::I128Le),
        "pubkey" => (32, 1, Codec::Pubkey),
        _ => return Ty::Unsupported,
    };
    Ty::Scalar { size, align, codec }
}

impl Ty {
    fn unit_enum_len(&self) -> Option<usize> {
        match self {
            Ty::Enum(variants) if variants.iter().all(|(_, fields)| fields.is_empty()) => {
                Some(variants.len())
            }
            _ => None,
        }
    }

    /// Borsh width when it does not depend on the data.
    fn borsh_width(&self) -> Option<usize> {
        match self {
            Ty::Scalar { size, .. } => Some(*size),
            Ty::Array(elem, n) => elem.borsh_width()?.checked_mul(*n),
            Ty::Struct { fields, .. } => fields.iter().map(|(_, t)| t.borsh_width()).sum(),
            Ty::Enum(_) => self.unit_enum_len().map(|_| 1),
            Ty::Option(_) | Ty::Vec(_) | Ty::String | Ty::Unsupported => None,
        }
    }

    /// `#[repr(C)]` (size, align). Enums, options, vecs, strings are not zero-copy.
    fn repr_c(&self) -> Option<(usize, usize)> {
        match self {
            Ty::Scalar { size, align, .. } => Some((*size, *align)),
            Ty::Array(elem, n) => {
                let (size, align) = elem.repr_c()?;
                Some((size.checked_mul(*n)?, align))
            }
            Ty::Struct { fields, .. } => {
                let parts = repr_c_parts(fields)?;
                let align = parts.iter().map(|(_, _, a)| *a).max().unwrap_or(1);
                Some((repr_c_width(&parts), align))
            }
            _ => None,
        }
    }

    /// Borsh layout for `observe_packed`. `None` = unsupported somewhere inside.
    fn layout(&self) -> Option<Layout> {
        Some(match self {
            Ty::Scalar { size, .. } => Layout::Fixed(*size),
            Ty::Array(elem, n) => match elem.borsh_width() {
                Some(w) => Layout::Fixed(w.checked_mul(*n)?),
                None => Layout::Array(Box::new(elem.layout()?), *n),
            },
            Ty::Option(inner) => Layout::Option(Box::new(inner.layout()?)),
            Ty::Vec(inner) => Layout::Vec(Box::new(inner.layout()?)),
            Ty::String => Layout::String,
            Ty::Struct { fields, .. } => Layout::Struct(field_layouts(fields)?),
            Ty::Enum(_) if self.unit_enum_len().is_some() => Layout::Fixed(1),
            Ty::Enum(variants) => Layout::Enum(
                variants
                    .iter()
                    .map(|(v, fields)| Some((v.clone(), Layout::Struct(field_layouts(fields)?))))
                    .collect::<Option<_>>()?,
            ),
            Ty::Unsupported => return None,
        })
    }

    /// Codec keys follow `Layout` paths: struct `.field`, enum `.Variant.field`,
    /// option / vec / array elements share the container's key. A fixed-width
    /// array is one `Bytes` slot in both cameras.
    fn add_codecs(&self, path: &str, codecs: &mut Codecs) {
        match self {
            Ty::Scalar { codec, .. } => {
                codecs.0.insert(path.into(), *codec);
            }
            Ty::Array(elem, _) if elem.borsh_width().is_some() => {
                codecs.0.insert(path.into(), Codec::Bytes);
            }
            Ty::Array(inner, _) | Ty::Option(inner) | Ty::Vec(inner) => {
                inner.add_codecs(path, codecs)
            }
            Ty::Struct { fields, .. } => {
                for (name, ty) in fields {
                    ty.add_codecs(&format!("{path}.{name}"), codecs);
                }
            }
            Ty::Enum(_) if self.unit_enum_len().is_some() => {
                codecs.0.insert(path.into(), Codec::Enum);
            }
            Ty::Enum(variants) => {
                for (variant, fields) in variants {
                    for (name, ty) in fields {
                        ty.add_codecs(&format!("{path}.{variant}.{name}"), codecs);
                    }
                }
            }
            Ty::String | Ty::Unsupported => {}
        }
    }

    /// Free invariants the IDL states: a unit enum's byte ∈ its variant
    /// indices; a struct is walked by `nested`.
    fn invariants(&self) -> Vec<Invariant> {
        if let Some(n) = self.unit_enum_len() {
            let indices: Vec<String> = (0..n).map(|i| i.to_string()).collect();
            let refs: Vec<&str> = indices.iter().map(String::as_str).collect();
            return vec![one_of(&refs)];
        }
        match self {
            Ty::Struct { name, fields } => vec![nested(sub_schema(name, fields))],
            _ => vec![],
        }
    }
}

fn field_layouts(fields: &[(String, Ty)]) -> Option<Vec<(String, Layout)>> {
    fields
        .iter()
        .map(|(name, ty)| Some((name.clone(), ty.layout()?)))
        .collect()
}

fn repr_c_parts(fields: &[(String, Ty)]) -> Option<Vec<(String, usize, usize)>> {
    fields
        .iter()
        .map(|(name, ty)| ty.repr_c().map(|(size, align)| (name.clone(), size, align)))
        .collect()
}

/// The record a packed `Struct` photographs: values only, so no geometry.
fn sub_schema(name: &str, fields: &[(String, Ty)]) -> Schema {
    Schema {
        name: name.into(),
        width: None,
        fields: fields
            .iter()
            .map(|(field, ty)| path_field(field, ty.invariants()))
            .collect(),
        rewrites: vec![],
        rest: None,
    }
}

/// Fixed prefix of `fields`: `(offset, size)` relative to the struct start,
/// and the struct width when every field is fixed.
fn placements(ser: Serialization, fields: &[(String, Ty)]) -> (Vec<(usize, usize)>, Option<usize>) {
    match ser {
        Serialization::Borsh => {
            let mut at = 0;
            let mut placed = Vec::new();
            for (_, ty) in fields {
                let Some(w) = ty.borsh_width() else {
                    return (placed, None);
                };
                placed.push((at, w));
                at += w;
            }
            (placed, Some(at))
        }
        Serialization::Bytemuck => {
            let parts: Vec<_> = fields
                .iter()
                .map_while(|(name, ty)| ty.repr_c().map(|(s, a)| (name.clone(), s, a)))
                .collect();
            let placed = repr_c_offsets(&parts)
                .into_iter()
                .map(|(_, offset, size)| (offset, size))
                .collect();
            let width = (parts.len() == fields.len()).then(|| repr_c_width(&parts));
            (placed, width)
        }
    }
}

/// Schema fields, codecs and layouts of one struct body.
pub(crate) struct Body {
    pub fields: Vec<Field>,
    pub codecs: Codecs,
    pub layouts: Vec<(String, Layout)>,
    pub width: Option<usize>,
}

/// Write the body that starts at byte `start`.
///
/// - Schema field names are `key_prefix + name`; codec keys are unprefixed
///   (as `observe_instruction` reads them).
/// - Fixed prefix → declared geometry. The first field whose width depends
///   on the data (or is unsupported) and every later field get `wire: None`.
/// - `flatten`: a fixed struct in the prefix is also seated leaf by leaf
///   (`terms.fee_bps`) for the fixed camera, and its own field carries no
///   geometry (it would overlap its leaves). Without `flatten` (instruction
///   data, read only by the packed camera) the struct is one seated field.
/// - Layouts (Borsh only) stop at the first unsupported field: a later
///   layout could not be seated.
pub(crate) fn body(
    ser: Serialization,
    key_prefix: &str,
    start: usize,
    fields: &[(String, Ty)],
    flatten: bool,
) -> Body {
    let (placed, width) = placements(ser, fields);
    let mut out = Body {
        fields: Vec::new(),
        codecs: Codecs::default(),
        layouts: Vec::new(),
        width: width.map(|w| start + w),
    };
    let mut layouts_open = ser == Serialization::Borsh;
    for (i, (name, ty)) in fields.iter().enumerate() {
        let key = format!("{key_prefix}{name}");
        ty.add_codecs(name, &mut out.codecs);
        if layouts_open {
            match ty.layout() {
                Some(layout) => out.layouts.push((name.clone(), layout)),
                None => layouts_open = false,
            }
        }
        match (placed.get(i), ty) {
            (Some((offset, _)), Ty::Struct { fields: inner, .. }) if flatten => {
                out.fields.push(unseated(&key, ty.invariants()));
                seat_leaves(ser, &key, inner, start + offset, &mut out.fields);
            }
            (Some((offset, size)), _) => {
                out.fields
                    .push(account_field(&key, start + offset, *size, ty.invariants()));
            }
            (None, _) => out.fields.push(unseated(&key, ty.invariants())),
        }
    }
    out
}

/// `key.leaf` at its absolute offset; nested structs recurse (their leaves
/// carry the leaf invariants; the walk of the whole struct is the parent's `nested`).
fn seat_leaves(
    ser: Serialization,
    key: &str,
    fields: &[(String, Ty)],
    base: usize,
    out: &mut Vec<Field>,
) {
    let (placed, _) = placements(ser, fields);
    for ((name, ty), (offset, size)) in fields.iter().zip(placed) {
        let leaf = format!("{key}.{name}");
        match ty {
            Ty::Struct { fields: inner, .. } => seat_leaves(ser, &leaf, inner, base + offset, out),
            _ => out.push(account_field(&leaf, base + offset, size, ty.invariants())),
        }
    }
}

/// A wire field whose position this Schema cannot declare.
fn unseated(name: &str, invariants: Vec<Invariant>) -> Field {
    Field {
        name: name.into(),
        locator: Locator::Wire(name.into()),
        invariants,
        wire: None,
    }
}
