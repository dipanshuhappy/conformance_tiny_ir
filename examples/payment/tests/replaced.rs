//! The validity tests this crate no longer has.
//!
//! The old suite built one illegal `Payment` per test and asserted it was
//! rejected. Each of those is now a build failure: the value cannot be
//! constructed in this crate at all. This file is the proof — it appends each
//! former test's illegal value to a copy of this crate's source and requires
//! `cargo build` to fail for the reason the old assertion checked. The copy
//! untouched must build: that is the old acceptance suite, absorbed too.

use std::path::Path;
use std::process::Command;

/// A former test: its name, the illegal value it built, and the reason the
/// old assertion checked for.
const FORMER_TESTS: &[(&str, &str, &str)] = &[
    (
        "unknown_method_is_rejected",
        r#"pub fn pay_by_crypto() -> Payment { Payment { method: "crypto".into(), card_number: None, vpa: None } }"#,
        r#"`method` = "crypto" not in ["card", "upi", "cash"]"#,
    ),
    (
        "card_without_number_is_rejected",
        r#"pub fn bare_card() -> Payment { Payment { method: "card".into(), card_number: None, vpa: None } }"#,
        "field `card_number` is absent",
    ),
    (
        "upi_without_address_is_rejected",
        r#"pub fn strip_vpa(mut p: Payment) -> Payment { p.method = "upi".into(); p.vpa = None; p }"#,
        "field `vpa` is absent",
    ),
    (
        "short_card_number_is_rejected",
        r#"pub fn short() -> Payment { Payment::card("4111") }"#,
        r#"`card_number` = "4111""#,
    ),
    (
        "address_without_at_is_rejected",
        r#"pub fn no_at() -> Payment { Payment::upi("nobody") }"#,
        r#"`vpa` = "nobody""#,
    ),
];

struct Copy {
    dir: std::path::PathBuf,
    lib: String,
}

impl Copy {
    fn new() -> Copy {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("replaced");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let manifest = format!(
            "[package]\nname = \"replaced\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n\n\
             [dependencies]\nconformance_lang = {{ path = {:?} }}\nconformance_macros = {{ path = {:?} }}\n",
            here.join("../../conformance_lang"),
            here.join("../../conformance_macros"),
        );
        std::fs::write(dir.join("Cargo.toml"), manifest).unwrap();
        let lib = std::fs::read_to_string(here.join("src/lib.rs")).unwrap();
        Copy { dir, lib }
    }

    /// Build the copy with `extra` appended to its source; the build's stderr.
    fn build_with(&self, extra: &str) -> (bool, String) {
        std::fs::write(self.dir.join("src/lib.rs"), format!("{}\n{extra}\n", self.lib)).unwrap();
        let out = Command::new(env!("CARGO"))
            .arg("build")
            .arg("--quiet")
            .current_dir(&self.dir)
            .env("CARGO_TARGET_DIR", Path::new(env!("CARGO_TARGET_TMPDIR")).join("replaced-target"))
            .env_remove("CONFORMANCE")
            .output()
            .expect("cargo runs");
        (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

#[test]
fn every_former_validity_test_is_now_a_build_failure() {
    let copy = Copy::new();

    // The old acceptance tests: a legal crate builds. (Also the guard that
    // the failures below mean something.)
    let (ok, stderr) = copy.build_with("");
    assert!(ok, "the crate itself must build:\n{stderr}");

    for (former_test, illegal, reason) in FORMER_TESTS {
        let (ok, stderr) = copy.build_with(illegal);
        assert!(!ok, "{former_test}: the build accepted what the old test rejected");
        assert!(
            stderr.contains(reason),
            "{former_test}: the build must fail for the old test's reason ({reason});\n{stderr}"
        );
    }

    // And the old suites' shared fixture survives only by saying why.
    let fixture = r#"#[conformance_macros::except("fixture for a doc example")]
pub fn one_bad_payment() -> Payment { Payment { method: "card".into(), card_number: None, vpa: None } }"#;
    let (ok, stderr) = copy.build_with(fixture);
    assert!(ok, "an excepted fixture builds:\n{stderr}");
    let unexplained = fixture.replace(r#"#[conformance_macros::except("fixture for a doc example")]"#, "");
    let (ok, _) = copy.build_with(&unexplained);
    assert!(!ok, "without the reason it does not");
}
