//! A payment, with its legality on the struct instead of in a test file.
//!
//! This crate has **no validity tests**. The rules below are checked by
//! `cargo build` against every place a `Payment` is made or changed in this
//! crate — see `tests/replaced.rs` for the tests that used to exist, and the
//! proof that the build catches each one. What remains in `tests/behavior.rs`
//! is what a schema cannot say: behavior, and values that arrive at runtime.

use conformance_macros::Schema;

#[derive(Schema)]
pub struct Payment {
    /// How it is paid.
    #[enum_("card", "upi", "cash")]
    pub method: String,
    /// A card payment names its card: 16 digits. A pattern is data, so this
    /// rule runs at `cargo build` too — a `#[refine(|s| …)]` closure would be
    /// runtime only, because the macro cannot run code it can only read.
    #[required_if(method = "card")]
    #[matches("[0-9]{16}")]
    pub card_number: Option<String>,
    /// A UPI payment names its address: something at something.
    #[required_if(method = "upi")]
    #[matches(".+@.+")]
    pub vpa: Option<String>,
}

impl Payment {
    pub fn card(number: &str) -> Payment {
        Payment {
            method: "card".into(),
            card_number: Some(number.into()),
            vpa: None,
        }
    }

    pub fn upi(address: &str) -> Payment {
        Payment {
            method: "upi".into(),
            card_number: None,
            vpa: Some(address.into()),
        }
    }

    pub fn cash() -> Payment {
        Payment {
            method: "cash".into(),
            card_number: None,
            vpa: None,
        }
    }

    /// The fee, in basis points. Behavior — legal is not the same as right,
    /// so this is what the remaining tests are about.
    pub fn fee_bps(&self) -> u32 {
        match self.method.as_str() {
            "card" => 150,
            _ => 0,
        }
    }
}

/// The one illegal value this crate builds on purpose — the old suite built
/// one of these in every rejection test. It needs a reason, or the crate
/// does not build.
#[conformance_macros::except("fixture: the illegal payment the docs show")]
pub fn illegal_fixture() -> Payment {
    Payment {
        method: "card".into(),
        card_number: None,
        vpa: None,
    }
}
