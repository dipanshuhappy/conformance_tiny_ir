//! `[package.metadata.conformance]` in a crate's `Cargo.toml`, and the
//! `CONFORMANCE` variable, decide what `cargo build` does with what the walk
//! finds. These tests run a real `cargo build` on small crates.

use std::path::{Path, PathBuf};
use std::process::Command;

const MSG: &str = r#"use conformance_macros::Schema;

#[derive(Schema, Default)]
pub struct Msg {
    #[enum_("hi", "bye")]
    pub kind: String,
    #[required_if(kind = "hi")]
    pub name: Option<String>,
}
"#;

/// Says hi, and leaves the name absent: illegal.
const ILLEGAL: &str = r#"pub fn greet(mut m: Msg) -> Msg { m.kind = "hi".into(); m.name = None; m }"#;
/// Says hi, and never writes the name: the build cannot tell.
const UNKNOWN: &str = r#"pub fn later() -> Msg { let mut m = Msg::default(); m.kind = "hi".into(); m }"#;

struct Built {
    ok: bool,
    stderr: String,
}

/// A crate with `metadata` under `[package.metadata.conformance]` and these
/// files, built with `CONFORMANCE` set to `env` (or not set).
struct Probe {
    dir: PathBuf,
}

impl Probe {
    fn new(name: &str, metadata: &str, files: &[(&str, &str)]) -> Probe {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("config").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let manifest = format!(
            "[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n\
             [workspace]\n\n\
             [dependencies]\nconformance_lang = {{ path = {:?} }}\nconformance_macros = {{ path = {:?} }}\n\n{metadata}\n",
            here.join("../conformance_lang"),
            here,
        );
        std::fs::write(dir.join("Cargo.toml"), manifest).unwrap();
        for (file, text) in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Probe { dir }
    }

    fn set_metadata(&self, metadata: &str) {
        let path = self.dir.join("Cargo.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        let head = text.split("[package.metadata.conformance]").next().unwrap().to_string();
        std::fs::write(path, format!("{head}{metadata}\n")).unwrap();
    }

    fn build(&self, env: Option<&str>) -> Built {
        let mut cmd = Command::new(env!("CARGO"));
        cmd.arg("build").arg("--quiet").current_dir(&self.dir);
        // One target dir for every probe: the dependencies are built once.
        cmd.env("CARGO_TARGET_DIR", Path::new(env!("CARGO_TARGET_TMPDIR")).join("config-target"));
        match env {
            Some(v) => cmd.env("CONFORMANCE", v),
            None => cmd.env_remove("CONFORMANCE"),
        };
        let out = cmd.output().expect("cargo runs");
        Built {
            ok: out.status.success(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }
}

fn main_rs(body: &str) -> String {
    format!("{MSG}\n{body}\nfn main() {{}}\n")
}

#[test]
fn with_no_setting_an_illegal_value_fails_the_build() {
    let p = Probe::new("cfg_default", "", &[("src/main.rs", &main_rs(ILLEGAL))]);
    let b = p.build(None);
    assert!(!b.ok, "{}", b.stderr);
    assert!(b.stderr.contains("field `name` is absent"), "{}", b.stderr);
}

#[test]
fn check_warn_reports_and_builds() {
    let p = Probe::new("cfg_warn", "[package.metadata.conformance]\ncheck = \"warn\"", &[("src/main.rs", &main_rs(ILLEGAL))]);
    let b = p.build(None);
    assert!(b.ok, "{}", b.stderr);
    assert!(b.stderr.contains("warning") && b.stderr.contains("field `name` is absent"), "{}", b.stderr);
}

#[test]
fn check_off_does_not_walk() {
    let p = Probe::new("cfg_off", "[package.metadata.conformance]\ncheck = \"off\"", &[("src/main.rs", &main_rs(ILLEGAL))]);
    let b = p.build(None);
    assert!(b.ok, "{}", b.stderr);
    assert!(!b.stderr.contains("conformance"), "{}", b.stderr);
}

/// The variable wins over the file, and a change to either is a new build.
#[test]
fn the_variable_overrides_the_file_and_each_change_rebuilds() {
    let p = Probe::new("cfg_env", "[package.metadata.conformance]\ncheck = \"error\"", &[("src/main.rs", &main_rs(ILLEGAL))]);
    assert!(!p.build(None).ok);
    assert!(p.build(Some("off")).ok, "CONFORMANCE=off skips it");
    let warned = p.build(Some("warn"));
    assert!(warned.ok && warned.stderr.contains("field `name` is absent"), "{}", warned.stderr);
    // back to the file's word: the earlier success is not reused
    assert!(!p.build(None).ok, "the variable is tracked");
    // the file's word changes, and nothing else
    p.set_metadata("[package.metadata.conformance]\ncheck = \"off\"");
    assert!(p.build(None).ok, "Cargo.toml is tracked");
    assert!(!p.build(Some("error")).ok);
}

#[test]
fn exclude_leaves_a_file_out() {
    let p = Probe::new(
        "cfg_exclude",
        "[package.metadata.conformance]\nexclude = [\"src/fixtures.rs\"]",
        &[("src/main.rs", &format!("{MSG}\nmod fixtures;\nfn main() {{}}\n")), ("src/fixtures.rs", &format!("use crate::Msg;\n{ILLEGAL}\n"))],
    );
    assert!(p.build(None).ok, "the fixture is not walked");
    p.set_metadata("[package.metadata.conformance]\nexclude = []");
    assert!(!p.build(None).ok, "and without the exclude it is");
    // excluding what is not there leaves out nothing, and is not an error
    p.set_metadata("[package.metadata.conformance]\nexclude = [\"src/no_such_dir\"]");
    let b = p.build(None);
    assert!(!b.ok && b.stderr.contains("field `name` is absent"), "{}", b.stderr);
    // but walking a path that is not there would walk less: an error that names it
    p.set_metadata("[package.metadata.conformance]\npaths = [\"src/no_such_dir\"]");
    let b = p.build(None);
    assert!(!b.ok && b.stderr.contains("src/no_such_dir") && b.stderr.contains("does not exist"), "{}", b.stderr);
}

#[test]
fn paths_say_where_to_walk() {
    let p = Probe::new(
        "cfg_paths",
        "[package.metadata.conformance]\npaths = [\"src/core\"]",
        &[
            ("src/main.rs", &format!("{MSG}\nmod core;\nmod other;\nfn main() {{}}\n")),
            ("src/core/mod.rs", "use crate::Msg;\npub fn fine(mut m: Msg) -> Msg { m.kind = \"bye\".into(); m }\n"),
            ("src/other.rs", &format!("use crate::Msg;\n{ILLEGAL}\n")),
        ],
    );
    assert!(p.build(None).ok, "src/other.rs is not walked");
    p.set_metadata("[package.metadata.conformance]\npaths = [\"src/other.rs\"]");
    assert!(!p.build(None).ok, "a file can be named too");
}

#[test]
fn cannot_tell_warn_shows_where_the_build_could_not_decide() {
    let p = Probe::new("cfg_cannot", "", &[("src/main.rs", &main_rs(UNKNOWN))]);
    let quiet = p.build(None);
    assert!(quiet.ok && !quiet.stderr.contains("could not decide"), "{}", quiet.stderr);
    p.set_metadata("[package.metadata.conformance]\ncannot-tell = \"warn\"");
    let shown = p.build(None);
    assert!(shown.ok, "{}", shown.stderr);
    assert!(shown.stderr.contains("could not decide") && shown.stderr.contains("name"), "{}", shown.stderr);
}

/// A setting that cannot be read is a wiring error: it fails the build, and
/// says which setting. It is never quietly the default.
#[test]
fn a_setting_that_cannot_be_read_fails_the_build_and_names_it() {
    let p = Probe::new("cfg_bad", "[package.metadata.conformance]\ncheck = \"loud\"", &[("src/main.rs", &main_rs(""))]);
    let b = p.build(None);
    assert!(!b.ok && b.stderr.contains("check") && b.stderr.contains("loud"), "{}", b.stderr);
    p.set_metadata("[package.metadata.conformance]\nchek = \"off\"");
    let b = p.build(None);
    assert!(!b.ok && b.stderr.contains("chek"), "{}", b.stderr);
    p.set_metadata("[package.metadata.conformance]\npaths = \"src\"");
    let b = p.build(None);
    assert!(!b.ok && b.stderr.contains("paths"), "{}", b.stderr);
    p.set_metadata("");
    let b = p.build(Some("loud"));
    assert!(!b.ok && b.stderr.contains("CONFORMANCE") && b.stderr.contains("loud"), "{}", b.stderr);
}

/// `#[matches("…")]` is a pattern, and a pattern is data: it is scored at
/// `cargo build`, unlike a `#[refine(|s| …)]` closure, which the macro can
/// only read. A pattern that does not compile is a build error naming the
/// field — never a dropped rule.
#[test]
fn a_matches_pattern_is_build_checked_and_a_bad_one_names_its_field() {
    let code = r#"use conformance_macros::Schema;
#[derive(Schema)]
pub struct Code {
    #[matches("[0-9]{2}")]
    pub code: String,
}
pub fn bad(mut c: Code) -> Code { c.code = "7".into(); c }
fn main() {}
"#;
    let p = Probe::new("cfg_matches", "", &[("src/main.rs", code)]);
    let b = p.build(None);
    assert!(!b.ok, "a Known string outside the pattern fails the build");
    assert!(b.stderr.contains(r#"`code` = "7""#), "{}", b.stderr);

    let good = code.replace(r#""7""#, r#""07""#);
    let p = Probe::new("cfg_matches_ok", "", &[("src/main.rs", &good)]);
    let b = p.build(None);
    assert!(b.ok, "{}", b.stderr);

    let broken = code.replace("[0-9]{2}", "[");
    let p = Probe::new("cfg_matches_bad", "", &[("src/main.rs", &broken)]);
    let b = p.build(None);
    assert!(!b.ok);
    assert!(b.stderr.contains("not a pattern") && b.stderr.contains("`code`"), "{}", b.stderr);
}
