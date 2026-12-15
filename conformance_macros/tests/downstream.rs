//! The check crosses the crate boundary. A library's expand-time check walks
//! the library; a consumer building an illegal value was invisible. The
//! consumer closes that with one line in its own `build.rs`:
//!
//! ```rust,ignore
//! fn main() { conformance_lang::build::check(&plib::Pay::conformance_schema()); }
//! ```
//!
//! The schema arrives as a **value**, so closure refines run — downstream, the
//! build checks even what expand time cannot.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The library: one enum rule, and one closure refine (expand time cannot run
/// a closure; the downstream driver can).
const PLIB: &str = r#"use conformance_macros::Schema;

#[derive(Schema)]
pub struct Pay {
    #[enum_("card", "upi")]
    pub method: String,
    #[refine(|s| s.len() == 3)]
    pub code: Option<String>,
}
"#;

/// The consumer: builds an illegal `Pay` in its own code.
const BAD_APP: &str = r#"pub fn bad(mut p: plib::Pay) -> plib::Pay {
    p.method = "cash".into();
    p.code = Some("22".into());
    p
}
"#;

const GOOD_APP: &str = r#"pub fn good(mut p: plib::Pay) -> plib::Pay {
    p.method = "card".into();
    p.code = Some("123".into());
    p
}
"#;

const BUILD_RS: &str = r#"fn main() {
    conformance_lang::build::check(&plib::Pay::conformance_schema());
}
"#;

struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new() -> Scratch {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("downstream");
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["plib/src", "app/src"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let lang = here.join("../conformance_lang");
        let macros = here.to_path_buf();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[workspace]\nmembers = [\"plib\", \"app\"]\nresolver = \"2\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("plib/Cargo.toml"),
            format!(
                "[package]\nname = \"plib\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n\
                 [dependencies]\nconformance_lang = {{ path = {lang:?} }}\nconformance_macros = {{ path = {macros:?} }}\n"
            ),
        )
        .unwrap();
        std::fs::write(dir.join("plib/src/lib.rs"), PLIB).unwrap();
        std::fs::write(
            dir.join("app/Cargo.toml"),
            format!(
                "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n\
                 [dependencies]\nplib = {{ path = \"../plib\" }}\n\n\
                 [build-dependencies]\nplib = {{ path = \"../plib\" }}\nconformance_lang = {{ path = {lang:?}, features = [\"build\"] }}\n"
            ),
        )
        .unwrap();
        std::fs::write(dir.join("app/build.rs"), BUILD_RS).unwrap();
        std::fs::write(dir.join("app/src/lib.rs"), BAD_APP).unwrap();
        Scratch { dir }
    }

    fn app(&self, src: &str) {
        std::fs::write(self.dir.join("app/src/lib.rs"), src).unwrap();
    }

    /// The last recorded output of app's build script, wherever cargo put it.
    fn script_output(&self) -> String {
        let build = Path::new(env!("CARGO_TARGET_TMPDIR")).join("downstream-target/debug/build");
        let mut out = String::new();
        for ent in std::fs::read_dir(&build).into_iter().flatten().flatten() {
            let name = ent.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("app-") {
                if let Ok(text) = std::fs::read_to_string(ent.path().join("output")) {
                    out.push_str(&text);
                }
            } else if name == "app" {
                for sub in std::fs::read_dir(ent.path()).into_iter().flatten().flatten() {
                    if let Ok(text) = std::fs::read_to_string(sub.path().join("run/stdout")) {
                        out.push_str(&text);
                    }
                }
            }
        }
        out
    }

    fn build(&self, env: Option<&str>) -> (bool, String) {
        let mut cmd = Command::new(env!("CARGO"));
        cmd.arg("build").arg("-p").arg("app").current_dir(&self.dir);
        cmd.env("CARGO_TARGET_DIR", Path::new(env!("CARGO_TARGET_TMPDIR")).join("downstream-target"));
        match env {
            Some(v) => cmd.env("CONFORMANCE", v),
            None => cmd.env_remove("CONFORMANCE"),
        };
        let out = cmd.output().expect("cargo runs");
        (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

#[test]
fn a_consumer_crate_is_checked_by_its_own_build() {
    let s = Scratch::new();

    // The illegal value lives in the consumer. The library's own check never
    // saw it; the consumer's build.rs does — including the closure refine.
    let (ok, err) = s.build(None);
    assert!(!ok, "the consumer build must fail:\n{err}");
    assert!(err.contains(r#"`method` = "cash" not in ["card", "upi"]"#), "{err}");
    assert!(err.contains(r#"`code` = "22""#), "a closure refine ran downstream:\n{err}");

    // Legal code builds.
    s.app(GOOD_APP);
    let (ok, err) = s.build(None);
    assert!(ok, "{err}");

    // The consumer's own settings govern its driver: off skips, warn reports
    // and builds, and the variable is tracked — flipping it back re-fails.
    s.app(BAD_APP);
    let (ok, err) = s.build(Some("off"));
    assert!(ok, "CONFORMANCE=off skips the downstream check");
    assert!(!err.contains("conformance"), "off walks nothing and says nothing:\n{err}");
    let (ok, err) = s.build(Some("warn"));
    assert!(ok, "warn must not fail:\n{err}");
    assert!(err.contains("warning") && err.contains(r#"`method` = "cash""#), "{err}");
    let (ok, _) = s.build(None);
    assert!(!ok, "back to error: the variable is a tracked input");
    // The tracking is a declared input, not a cache accident: the script's
    // recorded output carries the directive.
    let recorded = s.script_output();
    assert!(recorded.contains("cargo:rerun-if-env-changed=CONFORMANCE"), "{recorded}");
    assert!(recorded.contains("cargo:rerun-if-changed="), "the walked files are inputs too");

    // A fixture is excused the same way, with a reason.
    s.app(&format!("#[conformance_macros::except(\"the doc example\")]\n{BAD_APP}"));
    let dep = "conformance_macros = { path = ";
    let manifest = std::fs::read_to_string(s.dir.join("app/Cargo.toml")).unwrap();
    if !manifest.contains(dep) {
        let macros = Path::new(env!("CARGO_MANIFEST_DIR"));
        std::fs::write(
            s.dir.join("app/Cargo.toml"),
            manifest.replace(
                "[build-dependencies]",
                &format!("conformance_macros = {{ path = {macros:?} }}\n\n[build-dependencies]"),
            ),
        )
        .unwrap();
    }
    let (ok, err) = s.build(None);
    assert!(ok, "an excepted fn is skipped downstream too:\n{err}");
}
