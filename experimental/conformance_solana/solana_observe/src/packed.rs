//! Borsh (packed) layouts: each field's extent is read from the data.
//!
//! DESIGN §Observe "Sequential wire construction": one `WireFragment` per
//! field, concatenated in wire order. The camera reads the tags / lengths, so
//! it knows which branch happened and builds only that fragment. The finished
//! fragment is seated at pos 1, then the decoded values are put on top.

use std::collections::BTreeMap;

use conformance_lang::{Fact, ValueCtx, WireFragment};

use crate::Codecs;

/// Borsh shape of one field.
///
/// Codec keys: a `Fixed` leaf is decoded with the codec named by its path.
/// `Struct` adds `.<field>` to the path; `Enum` adds `.<variant>`; `Option`,
/// `Vec` and `Array` elements share their container's path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Layout {
    /// `n` bytes, decoded by the codec at this path (no codec → `Unknown`).
    Fixed(usize),
    /// 1-byte tag: 0 → `Absent` (extent 1), 1 → payload (extent 1 + payload).
    Option(Box<Layout>),
    /// `u32` LE count, then elements → `Fact::Array`.
    Vec(Box<Layout>),
    /// `u32` LE byte length, then UTF-8 → `Lit` (invalid UTF-8 → `Unknown`).
    String,
    /// Fields in order → `Fact::Record` (walkable by `nested(schema)`).
    Struct(Vec<(String, Layout)>),
    /// Exactly `n` elements, no prefix → `Fact::Array`.
    Array(Box<Layout>, usize),
    /// 1-byte variant index. Unit variant (`Struct(vec![])`) → `Lit(index)`;
    /// a variant with data → `Record { variant: index, ..payload }`.
    Enum(Vec<(String, Layout)>),
}

/// Why the walk could not finish a field.
enum Stop {
    /// The bytes end inside this field → `Absent`.
    Truncated,
    /// A tag the layout cannot follow (option tag ∉ {0,1}, enum index out of
    /// range): the extent is unknown → `Unknown`.
    Unreadable,
}

/// Photograph Borsh bytes field by field.
///
/// - Field read in full → geometry `(pos, extent)` from the fragment, then its value.
/// - Bytes end inside a field → that field `Absent` (no geometry); every later
///   field gets no write (unobserved: we cannot seat what we cannot reach).
/// - Tag the layout cannot follow → that field `Unknown` (no geometry); later
///   fields unobserved.
pub fn observe_packed(codecs: &Codecs, layouts: &[(String, Layout)], bytes: &[u8]) -> ValueCtx {
    observe_packed_as("", codecs, layouts, bytes)
}

/// `observe_packed` writing each top-level field as `prefix + name`.
/// Codec keys stay unprefixed.
pub(crate) fn observe_packed_as(
    prefix: &str,
    codecs: &Codecs,
    layouts: &[(String, Layout)],
    bytes: &[u8],
) -> ValueCtx {
    let mut fragment = WireFragment::empty();
    let mut values = Vec::new();
    let mut rest = bytes;
    for (name, layout) in layouts {
        let key = format!("{prefix}{name}");
        match decode(layout, name, codecs, rest) {
            Ok((fact, extent)) => {
                fragment = fragment.concat(WireFragment::emit(&key, extent));
                values.push((key, fact));
                rest = &rest[extent..];
            }
            Err(Stop::Truncated) => {
                values.push((key, Fact::Absent));
                break;
            }
            Err(Stop::Unreadable) => {
                values.push((key, Fact::Unknown));
                break;
            }
        }
    }
    values
        .into_iter()
        .fold(fragment.observe(1), |ctx, (key, fact)| ctx.put(&key, fact))
}

/// Decode one field at the start of `bytes`: its value and its extent.
fn decode(layout: &Layout, path: &str, codecs: &Codecs, bytes: &[u8]) -> Result<(Fact, usize), Stop> {
    match layout {
        Layout::Fixed(n) => {
            let slot = bytes.get(..*n).ok_or(Stop::Truncated)?;
            let fact = codecs
                .0
                .get(path)
                .map_or(Fact::Unknown, |codec| codec.decode(slot));
            Ok((fact, *n))
        }
        Layout::Option(inner) => match bytes.first().ok_or(Stop::Truncated)? {
            0 => Ok((Fact::Absent, 1)),
            1 => {
                let (fact, n) = decode(inner, path, codecs, &bytes[1..])?;
                Ok((fact, 1 + n))
            }
            _ => Err(Stop::Unreadable),
        },
        Layout::Vec(inner) => {
            let count = u32_prefix(bytes)?;
            // Zero-width elements never run out of bytes; refuse to
            // materialize a count the buffer cannot bound.
            if min_extent(inner) == 0 && count > bytes.len() {
                return Ok((Fact::Unknown, 4));
            }
            let (xs, n) = decode_many(inner, path, codecs, &bytes[4..], count)?;
            Ok((Fact::Array(xs), 4 + n))
        }
        Layout::Array(inner, count) => {
            let (xs, n) = decode_many(inner, path, codecs, bytes, *count)?;
            Ok((Fact::Array(xs), n))
        }
        Layout::String => {
            let len = u32_prefix(bytes)?;
            let raw = bytes.get(4..4 + len).ok_or(Stop::Truncated)?;
            let fact = std::str::from_utf8(raw).map_or(Fact::Unknown, |s| Fact::Lit(s.into()));
            Ok((fact, 4 + len))
        }
        Layout::Struct(fields) => {
            let (record, n) = decode_struct(fields, path, codecs, bytes)?;
            Ok((Fact::Record(record), n))
        }
        Layout::Enum(variants) => {
            let index = usize::from(*bytes.first().ok_or(Stop::Truncated)?);
            let (variant, payload) = variants.get(index).ok_or(Stop::Unreadable)?;
            let path = format!("{path}.{variant}");
            let (payload, n) = match payload {
                Layout::Struct(fields) if fields.is_empty() => {
                    return Ok((Fact::Lit(index.to_string()), 1));
                }
                Layout::Struct(fields) => decode_struct(fields, &path, codecs, &bytes[1..])?,
                other => {
                    let (fact, n) = decode(other, &path, codecs, &bytes[1..])?;
                    (BTreeMap::from([("value".to_string(), fact)]), n)
                }
            };
            let mut record = BTreeMap::from([("variant".to_string(), Fact::Lit(index.to_string()))]);
            record.extend(payload);
            Ok((Fact::Record(record), 1 + n))
        }
    }
}

fn decode_struct(
    fields: &[(String, Layout)],
    path: &str,
    codecs: &Codecs,
    bytes: &[u8],
) -> Result<(BTreeMap<String, Fact>, usize), Stop> {
    let mut record = BTreeMap::new();
    let mut at = 0;
    for (name, layout) in fields {
        let (fact, n) = decode(layout, &format!("{path}.{name}"), codecs, &bytes[at..])?;
        record.insert(name.clone(), fact);
        at += n;
    }
    Ok((record, at))
}

fn decode_many(
    inner: &Layout,
    path: &str,
    codecs: &Codecs,
    bytes: &[u8],
    count: usize,
) -> Result<(Vec<Fact>, usize), Stop> {
    let mut xs = Vec::new();
    let mut at = 0;
    for _ in 0..count {
        let (fact, n) = decode(inner, path, codecs, &bytes[at..])?;
        xs.push(fact);
        at += n;
    }
    Ok((xs, at))
}

fn u32_prefix(bytes: &[u8]) -> Result<usize, Stop> {
    let raw: [u8; 4] = bytes
        .get(..4)
        .and_then(|b| b.try_into().ok())
        .ok_or(Stop::Truncated)?;
    Ok(u32::from_le_bytes(raw) as usize)
}

/// Fewest bytes a value of this layout can occupy.
fn min_extent(layout: &Layout) -> usize {
    match layout {
        Layout::Fixed(n) => *n,
        Layout::Option(_) | Layout::Enum(_) => 1,
        Layout::Vec(_) | Layout::String => 4,
        Layout::Struct(fields) => fields.iter().map(|(_, l)| min_extent(l)).sum(),
        Layout::Array(inner, n) => min_extent(inner).saturating_mul(*n),
    }
}
