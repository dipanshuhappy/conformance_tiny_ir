//! Solana account bytes as an Observe backend.
//!
//! An account is a fixed-width byte record: each Schema field is
//! `Locator::Wire` with declared geometry in `Field::wire`. This crate only
//! emits `Fact`s into a `ValueCtx`; it never decides Pass / Fail.
//!
//! Kernel positions are **1-based** (tiling Fails `pos == 0`): byte offset `k`
//! is `WireMeta { pos: Some(k + 1), .. }` and `Fact::Wire { pos: k + 1, .. }`.
//!
//! | Camera | Photo |
//! |---|---|
//! | `observe_account` | fixed layout: declared `Field::wire` geometry |
//! | `observe_envelope` | `owner_program` / `lamports` / `executable` / `data_len`, then `observe_account` |
//! | `packed::observe_packed` | Borsh: extents read from the data, one `WireFragment` |
//! | `instruction::observe_instruction` | `program_id`, `data.*`, `accounts.<name>` records |
//! | `spl::observe_token2022` | SPL base layout + Token-2022 TLV extensions |

use std::collections::BTreeMap;
use std::ops::Range;

use conformance_lang::{Atom, Fact, Field, GhostNs, Invariant, Locator, Schema, ValueCtx, WireMeta};

pub mod instruction;
pub mod packed;
pub mod spl;

pub use instruction::{observe_instruction, AccountMeta, Instruction};
pub use packed::{observe_packed, Layout};

/// How one wire slice becomes the `Known` string of its field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    U8,
    /// 1 byte, as a **number** — for integers that enter an order (`le_field`):
    /// order is about numbers, and the digits as text would order wrongly.
    /// Tags, enum indexes and other labels stay `U8` strings.
    U8Num,
    /// 8 bytes LE, as a **number** — for integers that enter an order
    /// (`le_field` on a token amount). A number is an `f64`, exact only up
    /// to 2^53: above that the value is `Unknown`, never a rounded guess.
    U64LeNum,
    U16Le,
    U32Le,
    U64Le,
    U128Le,
    I8,
    I16Le,
    I32Le,
    I64Le,
    I128Le,
    /// Rust `Display` of the `f32` (`"1.5"`, `"NaN"`).
    F32Le,
    /// Rust `Display` of the `f64`.
    F64Le,
    /// 1 byte: 0 → "false", 1 → "true".
    Bool,
    /// 32 bytes → base58.
    Pubkey,
    /// SPL `COption<Pubkey>`: 4-byte LE tag (0 None, 1 Some) + 32-byte payload.
    COptionPubkey,
    /// SPL `COption<u64>`: 4-byte LE tag (0 None, 1 Some) + 8-byte payload.
    COptionU64,
    /// Borsh `Option<Pubkey>`: 1-byte tag (0 None → exactly 1 byte, 1 Some → 33 bytes).
    /// Only meaningful on a slot seated by a sequential fragment (`packed`),
    /// because its width depends on the tag.
    OptionPubkey,
    /// Borsh `Option<u64>`: 1-byte tag (0 None → 1 byte, 1 Some → 9 bytes).
    OptionU64,
    /// Borsh unit enum: 1 byte → decimal variant index.
    Enum,
    /// Any width → lowercase hex.
    Bytes,
}

impl Codec {
    /// Decode one slice. A slice this codec cannot read as its type
    /// (wrong length, bool byte ∉ {0,1}, COption tag ∉ {0,1}) is `Unknown`:
    /// the camera saw bytes it cannot name. It is not `Fail`; legality is Eval's.
    pub fn decode(self, bytes: &[u8]) -> Fact {
        match self {
            Codec::U8 => le::<1>(bytes).map_or(Fact::Unknown, |b| lit(b[0])),
            Codec::U8Num => le::<1>(bytes).map_or(Fact::Unknown, |b| Fact::Num(b[0].into())),
            Codec::U64LeNum => le::<8>(bytes)
                .map(u64::from_le_bytes)
                .filter(|n| *n <= F64_EXACT)
                .map_or(Fact::Unknown, |n| Fact::Num(n as f64)),
            Codec::U16Le => le::<2>(bytes).map_or(Fact::Unknown, |b| lit(u16::from_le_bytes(b))),
            Codec::U32Le => le::<4>(bytes).map_or(Fact::Unknown, |b| lit(u32::from_le_bytes(b))),
            Codec::U64Le => le::<8>(bytes).map_or(Fact::Unknown, |b| lit(u64::from_le_bytes(b))),
            Codec::U128Le => {
                le::<16>(bytes).map_or(Fact::Unknown, |b| lit(u128::from_le_bytes(b)))
            }
            Codec::I8 => le::<1>(bytes).map_or(Fact::Unknown, |b| lit(i8::from_le_bytes(b))),
            Codec::I16Le => le::<2>(bytes).map_or(Fact::Unknown, |b| lit(i16::from_le_bytes(b))),
            Codec::I32Le => le::<4>(bytes).map_or(Fact::Unknown, |b| lit(i32::from_le_bytes(b))),
            Codec::I64Le => le::<8>(bytes).map_or(Fact::Unknown, |b| lit(i64::from_le_bytes(b))),
            Codec::I128Le => {
                le::<16>(bytes).map_or(Fact::Unknown, |b| lit(i128::from_le_bytes(b)))
            }
            Codec::F32Le => le::<4>(bytes).map_or(Fact::Unknown, |b| lit(f32::from_le_bytes(b))),
            Codec::F64Le => le::<8>(bytes).map_or(Fact::Unknown, |b| lit(f64::from_le_bytes(b))),
            Codec::Bool => match bytes {
                [0] => lit("false"),
                [1] => lit("true"),
                _ => Fact::Unknown,
            },
            Codec::Pubkey => match bytes.len() {
                32 => Fact::Lit(bs58::encode(bytes).into_string()),
                _ => Fact::Unknown,
            },
            Codec::COptionPubkey => coption(bytes, Codec::Pubkey),
            Codec::COptionU64 => coption(bytes, Codec::U64Le),
            Codec::OptionPubkey => borsh_option(bytes, Codec::Pubkey),
            Codec::OptionU64 => borsh_option(bytes, Codec::U64Le),
            Codec::Enum => match bytes {
                [b] => lit(b),
                _ => Fact::Unknown,
            },
            Codec::Bytes => Fact::Lit(hex::encode(bytes)),
        }
    }
}

/// 2^53: the largest integer an `f64` holds with every integer below it.
const F64_EXACT: u64 = 1 << 53;

fn lit(x: impl ToString) -> Fact {
    Fact::Lit(x.to_string())
}

fn le<const N: usize>(bytes: &[u8]) -> Option<[u8; N]> {
    bytes.try_into().ok()
}

fn coption(bytes: &[u8], payload: Codec) -> Fact {
    if bytes.len() < 4 {
        return Fact::Unknown;
    }
    let (tag, rest) = bytes.split_at(4);
    match u32::from_le_bytes([tag[0], tag[1], tag[2], tag[3]]) {
        0 => Fact::Absent,
        1 => payload.decode(rest),
        _ => Fact::Unknown,
    }
}

/// Borsh `Option<T>`: `[0]` is None; `[1, payload..]` is Some. Any other
/// slice (tag ∉ {0,1}, None with trailing bytes, wrong payload length) is `Unknown`.
fn borsh_option(bytes: &[u8], payload: Codec) -> Fact {
    match bytes {
        [0] => Fact::Absent,
        [1, rest @ ..] => payload.decode(rest),
        _ => Fact::Unknown,
    }
}

/// The fixed camera's namespace for `COption` tag facts. The 4-byte tag is
/// not a message field — seating it would overlap the COption span — but it
/// is a fact the camera read, and `{0, 1}` is the law. Writer-derived, so no
/// IDL field can collide with it and no other step can claim it.
pub fn coption_tag_ns() -> GhostNs {
    GhostNs::derive("solana:fixed-camera coption-tag v1")
}

/// The rule beside the writer: `#…/<field>` ∈ {0, 1}. Generated from the
/// same codecs the camera reads, so rule and ghost name the same place.
pub fn coption_tag_rules(codecs: &Codecs) -> Vec<Field> {
    let ns = coption_tag_ns();
    codecs
        .0
        .iter()
        .filter(|(_, c)| matches!(c, Codec::COptionPubkey | Codec::COptionU64))
        .map(|(name, _)| {
            path_field(
                &ns.key(name),
                vec![conformance_lang::one_of_atoms(vec![
                    Atom::Num(0.0),
                    Atom::Num(1.0),
                ])],
            )
        })
        .collect()
}

/// Field name → codec. A field with geometry but no codec is observed `Unknown`.
#[derive(Debug, Clone, Default)]
pub struct Codecs(pub BTreeMap<String, Codec>);

impl<S: Into<String>> FromIterator<(S, Codec)> for Codecs {
    fn from_iter<I: IntoIterator<Item = (S, Codec)>>(iter: I) -> Self {
        Codecs(iter.into_iter().map(|(k, c)| (k.into(), c)).collect())
    }
}

/// Schema sugar: a `Locator::Wire` field at byte `offset` (0-based) of `len` bytes.
pub fn account_field(name: &str, offset: usize, len: usize, invariants: Vec<Invariant>) -> Field {
    Field {
        name: name.into(),
        locator: Locator::Wire(name.into()),
        invariants,
        wire: Some(WireMeta {
            pos: Some(offset + 1),
            len: Some(len),
        }),
    }
}

/// Schema sugar: a `Locator::Path` field with no wire geometry (envelope /
/// instruction keys such as `owner_program`, `accounts.owner`).
pub fn path_field(name: &str, invariants: Vec<Invariant>) -> Field {
    Field {
        name: name.into(),
        locator: Locator::Path(name.into()),
        invariants,
        wire: None,
    }
}

/// Schema sugar: a `Locator::Tag(tag)` field with no wire geometry (its
/// position depends on the data, e.g. a Token-2022 TLV extension type id).
pub fn tag_field(name: &str, tag: &str, invariants: Vec<Invariant>) -> Field {
    Field {
        name: name.into(),
        locator: Locator::Tag(tag.into()),
        invariants,
        wire: None,
    }
}

/// 0-based byte range of a field's declared geometry. `None` = no full geometry.
pub fn byte_range(field: &Field) -> Option<Range<usize>> {
    let w = field.wire.as_ref()?;
    let start = w.pos?.checked_sub(1)?;
    Some(start..start + w.len?)
}

/// Photograph one account's data.
///
/// Per field with full declared geometry:
/// - slot inside `bytes` → `Fact::Wire` geometry, then the decoded value
///   (`ValueCtx` keeps geometry and values in separate maps, so both survive);
/// - slot past the end of `bytes` → `Fact::Absent` (we looked; it is not there);
/// - no codec for the field → `Fact::Unknown` value.
///
/// A field without geometry gets no write: unobserved.
pub fn observe_account(schema: &Schema, codecs: &Codecs, bytes: &[u8]) -> ValueCtx {
    schema.fields.iter().fold(ValueCtx::default(), |ctx, field| {
        let Some(range) = byte_range(field) else {
            return ctx;
        };
        let Some(slot) = bytes.get(range.clone()) else {
            return ctx.put(&field.name, Fact::Absent);
        };
        let codec = codecs.0.get(&field.name);
        let value = codec.map_or(Fact::Unknown, |codec| codec.decode(slot));
        let ctx = ctx
            .put(
                &field.name,
                Fact::Wire {
                    pos: range.start + 1,
                    len: range.len(),
                },
            )
            .put(&field.name, value);
        // A COption's tag is a fact of its own: a ghost, under the camera's
        // namespace. Too short to hold a tag → nothing written, rule open.
        match codec {
            Some(Codec::COptionPubkey | Codec::COptionU64) if slot.len() >= 4 => {
                let tag = u32::from_le_bytes([slot[0], slot[1], slot[2], slot[3]]);
                ctx.ghost(&coption_tag_ns(), &field.name, Fact::Num(tag.into()))
            }
            _ => ctx,
        }
    })
}

/// One account as the runtime holds it: who owns it, its balance, and its data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountEnvelope {
    pub owner: [u8; 32],
    pub lamports: u64,
    pub executable: bool,
    /// `None` = the source did not report it: `rent_epoch` stays unobserved.
    pub rent_epoch: Option<u64>,
    pub data: Vec<u8>,
}

/// Photograph an account envelope, then its data.
///
/// Envelope keys (values only, no geometry): `owner_program` (base58),
/// `lamports` (decimal), `executable` (`"true"` / `"false"`), `data_len`
/// (decimal), `rent_epoch` (decimal, only when reported). Then
/// `observe_account(schema, codecs, &env.data)` for the wire fields.
pub fn observe_envelope(schema: &Schema, codecs: &Codecs, env: &AccountEnvelope) -> ValueCtx {
    let ctx = ValueCtx::default()
        .put("owner_program", Codec::Pubkey.decode(&env.owner))
        .put("lamports", lit(env.lamports))
        .put("executable", lit(env.executable))
        .put("data_len", lit(env.data.len()));
    let ctx = match env.rent_epoch {
        Some(epoch) => ctx.put("rent_epoch", lit(epoch)),
        None => ctx,
    };
    merge(ctx, observe_account(schema, codecs, &env.data))
}

/// Last write wins: `from`'s values and geometry overwrite `into`'s.
pub(crate) fn merge(mut into: ValueCtx, from: ValueCtx) -> ValueCtx {
    for (field, val) in from.values {
        into.excluded.remove(&field);
        into.values.insert(field, val);
    }
    into.wire.extend(from.wire);
    for (field, lits) in from.excluded {
        into.excluded.entry(field).or_default().extend(lits);
    }
    into
}

/// `#[repr(C)]` / bytemuck field offsets: `(name, size, align)` in declaration
/// order → `(name, byte_offset, size)`. Bytes skipped for alignment are
/// padding: no field is seated there, and tiling treats holes as padding.
///
/// `align` must be a power of two (as in Rust); `0` is read as `1`.
pub fn repr_c_offsets(fields: &[(String, usize, usize)]) -> Vec<(String, usize, usize)> {
    let mut at = 0;
    fields
        .iter()
        .map(|(name, size, align)| {
            let offset = align_up(at, *align);
            at = offset + size;
            (name.clone(), offset, *size)
        })
        .collect()
}

/// `size_of` of the `#[repr(C)]` struct: end of the last field rounded up to
/// the largest field alignment. Use it as `schema.width`.
pub fn repr_c_width(fields: &[(String, usize, usize)]) -> usize {
    let end = repr_c_offsets(fields)
        .last()
        .map_or(0, |(_, offset, size)| offset + size);
    let align = fields.iter().map(|(_, _, a)| (*a).max(1)).max().unwrap_or(1);
    align_up(end, align)
}

fn align_up(at: usize, align: usize) -> usize {
    let align = align.max(1);
    at.div_ceil(align) * align
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codec_decodes_integers_le() {
        assert_eq!(Codec::U64Le.decode(&100u64.to_le_bytes()), lit(100));
        assert_eq!(Codec::U16Le.decode(&[0x01, 0x02]), lit(0x0201));
        assert_eq!(Codec::U64Le.decode(&[0; 4]), Fact::Unknown);
    }

    #[test]
    fn codec_u64_as_number_is_exact_or_unknown() {
        assert_eq!(Codec::U64LeNum.decode(&950u64.to_le_bytes()), Fact::Num(950.0));
        let edge = 1u64 << 53;
        assert_eq!(
            Codec::U64LeNum.decode(&edge.to_le_bytes()),
            Fact::Num(9_007_199_254_740_992.0),
            "2^53 is exact"
        );
        assert_eq!(
            Codec::U64LeNum.decode(&(edge + 1).to_le_bytes()),
            Fact::Unknown,
            "2^53 + 1 would round to 2^53: not a guess"
        );
        assert_eq!(Codec::U64LeNum.decode(&u64::MAX.to_le_bytes()), Fact::Unknown);
        assert_eq!(Codec::U64LeNum.decode(&[0; 4]), Fact::Unknown);
    }

    #[test]
    fn codec_coption_tag() {
        let mut none = vec![0u8; 12];
        assert_eq!(Codec::COptionU64.decode(&none), Fact::Absent);
        none[0] = 1;
        none[4] = 7;
        assert_eq!(Codec::COptionU64.decode(&none), lit(7));
        none[0] = 2;
        assert_eq!(Codec::COptionU64.decode(&none), Fact::Unknown);
    }

    #[test]
    fn codec_pubkey_base58_and_bool() {
        assert_eq!(
            Codec::Pubkey.decode(&[0u8; 32]),
            lit("11111111111111111111111111111111")
        );
        assert_eq!(Codec::Bool.decode(&[1]), lit("true"));
        assert_eq!(Codec::Bool.decode(&[2]), Fact::Unknown);
    }

    #[test]
    fn codec_decodes_signed_integers() {
        assert_eq!(Codec::I8.decode(&[0xff]), lit(-1));
        assert_eq!(Codec::I16Le.decode(&(-300i16).to_le_bytes()), lit(-300));
        assert_eq!(Codec::I32Le.decode(&(-70_000i32).to_le_bytes()), lit(-70_000));
        assert_eq!(Codec::I64Le.decode(&i64::MIN.to_le_bytes()), lit(i64::MIN));
        assert_eq!(Codec::I128Le.decode(&(-1i128).to_le_bytes()), lit(-1));
        for (codec, short) in [
            (Codec::I8, 0),
            (Codec::I16Le, 1),
            (Codec::I32Le, 3),
            (Codec::I64Le, 7),
            (Codec::I128Le, 15),
        ] {
            assert_eq!(codec.decode(&vec![0; short]), Fact::Unknown, "{codec:?}");
            assert_eq!(codec.decode(&vec![0; short + 2]), Fact::Unknown, "{codec:?}");
        }
    }

    #[test]
    fn codec_decodes_floats_display() {
        assert_eq!(Codec::F32Le.decode(&1.5f32.to_le_bytes()), lit("1.5"));
        assert_eq!(Codec::F64Le.decode(&(-0.25f64).to_le_bytes()), lit("-0.25"));
        assert_eq!(Codec::F64Le.decode(&f64::NAN.to_le_bytes()), lit("NaN"));
        assert_eq!(Codec::F32Le.decode(&[0; 8]), Fact::Unknown);
        assert_eq!(Codec::F64Le.decode(&[0; 4]), Fact::Unknown);
    }

    #[test]
    fn codec_borsh_option_one_byte_tag() {
        assert_eq!(Codec::OptionU64.decode(&[0]), Fact::Absent);
        let mut some = vec![1u8];
        some.extend_from_slice(&9u64.to_le_bytes());
        assert_eq!(Codec::OptionU64.decode(&some), lit(9));
        // tag ∉ {0,1}, None with trailing bytes, short payload, empty slice.
        assert_eq!(Codec::OptionU64.decode(&[2]), Fact::Unknown);
        assert_eq!(Codec::OptionU64.decode(&[0, 0]), Fact::Unknown);
        assert_eq!(Codec::OptionU64.decode(&some[..5]), Fact::Unknown);
        assert_eq!(Codec::OptionU64.decode(&[]), Fact::Unknown);

        assert_eq!(Codec::OptionPubkey.decode(&[0]), Fact::Absent);
        let mut key = vec![1u8];
        key.extend_from_slice(&[0u8; 32]);
        assert_eq!(
            Codec::OptionPubkey.decode(&key),
            lit("11111111111111111111111111111111")
        );
        assert_eq!(Codec::OptionPubkey.decode(&key[..32]), Fact::Unknown);
    }

    #[test]
    fn codec_enum_variant_index() {
        assert_eq!(Codec::Enum.decode(&[3]), lit(3));
        assert_eq!(Codec::Enum.decode(&[]), Fact::Unknown);
        assert_eq!(Codec::Enum.decode(&[0, 0]), Fact::Unknown);
    }

    /// `{ a: u8, b: u64, c: u16 }` → 0, 8, 16; size 24 (7 + 6 padding bytes).
    #[test]
    fn repr_c_offsets_align_fields() {
        let fields = vec![
            ("a".to_string(), 1, 1),
            ("b".to_string(), 8, 8),
            ("c".to_string(), 2, 2),
        ];
        assert_eq!(
            repr_c_offsets(&fields),
            vec![
                ("a".to_string(), 0, 1),
                ("b".to_string(), 8, 8),
                ("c".to_string(), 16, 2)
            ]
        );
        assert_eq!(repr_c_width(&fields), 24);
    }

    /// Padding is a tiling hole: garbage in it is never read, and Eval passes.
    #[test]
    fn repr_c_padding_is_a_hole() {
        let fields = vec![
            ("a".to_string(), 1, 1),
            ("b".to_string(), 8, 8),
            ("c".to_string(), 2, 2),
        ];
        let schema = Schema {
            name: "ReprC".into(),
            width: Some(repr_c_width(&fields)),
            fields: repr_c_offsets(&fields)
                .iter()
                .map(|(name, offset, size)| account_field(name, *offset, *size, vec![]))
                .collect(),
            rewrites: vec![],
            rest: None,
        };
        let codecs: Codecs = [("a", Codec::U8), ("b", Codec::U64Le), ("c", Codec::U16Le)]
            .into_iter()
            .collect();
        let mut bytes = vec![0xee; 24];
        bytes[0] = 7;
        bytes[8..16].copy_from_slice(&500u64.to_le_bytes());
        bytes[16..18].copy_from_slice(&9u16.to_le_bytes());
        let ctx = observe_account(&schema, &codecs, &bytes);
        assert_eq!(ctx.values["b"], conformance_lang::AbsVal::known("500"));
        assert_eq!(ctx.values["c"], conformance_lang::AbsVal::known("9"));
        let report = conformance_lang::eval_schema(&schema, &ctx, None);
        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }

    #[test]
    fn geometry_and_value_coexist_on_one_field() {
        let schema = Schema {
            name: "T".into(),
            width: Some(8),
            fields: vec![account_field("n", 0, 8, vec![])],
            rewrites: vec![],
            rest: None,
        };
        let codecs: Codecs = [("n", Codec::U64Le)].into_iter().collect();
        let ctx = observe_account(&schema, &codecs, &5u64.to_le_bytes());
        assert_eq!(ctx.values["n"], conformance_lang::AbsVal::known("5"));
        let w = &ctx.wire["n"];
        assert_eq!((w.pos, w.len), (Some(1), Some(8)));
    }
}
