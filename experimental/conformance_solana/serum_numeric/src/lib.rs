//! Numeric accounting coverage for the Tiny checker, on the deprecated
//! Serum DEX v1 (`4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn`).
//!
//! The subject under test is **Tiny**: does it report conformance, a
//! Known violation, or CantTell (Undecidable) — and is each verdict
//! honest? The bytes come from the real 2020 ELF run under LiteSVM
//! (`world`), and from real mainnet markets (fixtures).
//!
//! | Module | Role |
//! |---|---|
//! | `world` | the program's execution — produces bytes |
//! | `camera` | Observe: bytes → photos (`U64LeNum` numbers + `U64Le` digits) |
//! | `arith` | exact integer arithmetic; the one door into a photo (`exact_num`) |
//! | `ghosts` | computed facts: per-step steps and the trace fold |
//! | `rules` | the laws: existing arms on paths and ghost places |
//!
//! Schema · Observe · Eval as everywhere: the ghosts compute, Eval only
//! compares.

pub mod arith;
pub mod camera;
pub mod ghosts;
pub mod rules;
pub mod world;
