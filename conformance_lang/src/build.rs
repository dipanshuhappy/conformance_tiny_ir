//! The build-side driver and its settings — `[package.metadata.conformance]`
//! in a crate's `Cargo.toml`, and `CONFORMANCE`, which overrides `check` for
//! one run. Two drivers obey one law here: the derive's expand-time check, and
//! [`check`], the one-liner for a **consumer crate's** `build.rs`.
//!
//! The derive runs where the struct is defined. A downstream crate building an
//! illegal value is invisible to it — so the consumer checks itself:
//!
//! ```rust,ignore
//! // build.rs, with the library and this crate as build-dependencies
//! fn main() { conformance_lang::build::check(&plib::Pay::conformance_schema()); }
//! ```
//!
//! Here the schema is a **value**, so closure refines run — the downstream
//! check scores what expand time can only skip.

use std::path::{Path, PathBuf};

use crate::ir::Schema;
use crate::unfold::eval_files;

/// What the build does with what the walk finds.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Check {
    Error,
    Warn,
    Off,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum CannotTell {
    Ignore,
    Warn,
}

/// `[package.metadata.conformance]`, then `CONFORMANCE`, which wins for `check`.
/// A setting that cannot be read is an error, never quietly the default.
#[derive(Debug)]
pub struct Config {
    pub check: Check,
    pub cannot_tell: CannotTell,
    pub paths: Vec<String>,
    pub exclude: Vec<String>,
}

const SETTINGS: &str = "check, cannot-tell, paths, exclude";

impl Config {
    pub fn read(root: &Path) -> Result<Config, String> {
        let text = std::fs::read_to_string(root.join("Cargo.toml"))
            .map_err(|e| format!("cannot read Cargo.toml: {e}"))?;
        let env = std::env::var("CONFORMANCE").ok().filter(|v| !v.is_empty());
        Config::parse(&text, env.as_deref())
    }

    pub fn parse(manifest: &str, env: Option<&str>) -> Result<Config, String> {
        let table: toml::Table = manifest
            .parse()
            .map_err(|e| format!("cannot read Cargo.toml: {e}"))?;
        let mut config = Config {
            check: Check::Error,
            cannot_tell: CannotTell::Ignore,
            paths: vec!["src".into()],
            exclude: vec![],
        };
        let section = table
            .get("package")
            .and_then(|p| p.get("metadata"))
            .and_then(|m| m.get("conformance"));
        if let Some(section) = section {
            let section = section
                .as_table()
                .ok_or("[package.metadata.conformance] must be a table")?;
            for (key, value) in section {
                let what = || format!("`{key} = {value}` in [package.metadata.conformance]");
                match key.as_str() {
                    "check" => {
                        config.check = value
                            .as_str()
                            .and_then(parse_check)
                            .ok_or_else(|| format!("{}: expected \"error\", \"warn\" or \"off\"", what()))?
                    }
                    "cannot-tell" => {
                        config.cannot_tell = match value.as_str() {
                            Some("ignore") => CannotTell::Ignore,
                            Some("warn") => CannotTell::Warn,
                            _ => return Err(format!("{}: expected \"ignore\" or \"warn\"", what())),
                        }
                    }
                    "paths" | "exclude" => {
                        let list = value
                            .as_array()
                            .and_then(|xs| xs.iter().map(|x| x.as_str().map(str::to_string)).collect::<Option<Vec<_>>>())
                            .ok_or_else(|| format!("{}: expected a list of paths, like [\"src\"]", what()))?;
                        if key == "paths" {
                            config.paths = list;
                        } else {
                            config.exclude = list;
                        }
                    }
                    other => {
                        return Err(format!(
                            "unknown setting `{other}` in [package.metadata.conformance]; the settings are {SETTINGS}"
                        ))
                    }
                }
            }
        }
        if let Some(v) = env {
            config.check =
                parse_check(v).ok_or_else(|| format!("CONFORMANCE={v}: expected error, warn or off"))?;
        }
        Ok(config)
    }

    /// The `.rs` files under `paths`, less those under `exclude`, from the crate root.
    pub fn files(&self, root: &Path) -> Result<Vec<PathBuf>, String> {
        let at = |p: &String| {
            let full = root.join(p);
            full.canonicalize()
                .map_err(|_| format!("`{p}` in [package.metadata.conformance] does not exist"))
        };
        // A path in `exclude` that is not there leaves out nothing: walking more
        // is never the unsafe side. A path in `paths` that is not there would
        // quietly walk less, so it is an error.
        let excluded: Vec<PathBuf> = self.exclude.iter().filter_map(|p| root.join(p).canonicalize().ok()).collect();
        let mut files = Vec::new();
        for path in self.paths.iter().map(at) {
            let path = path?;
            if path.is_dir() {
                collect_rs(&path, &mut files).map_err(|e| format!("{}: {e}", path.display()))?;
            } else {
                files.push(path);
            }
        }
        files.retain(|f| !excluded.iter().any(|x| f.starts_with(x)));
        files.sort();
        files.dedup();
        Ok(files)
    }
}

fn parse_check(v: &str) -> Option<Check> {
    match v {
        "error" => Some(Check::Error),
        "warn" => Some(Check::Warn),
        "off" => Some(Check::Off),
        _ => None,
    }
}

/// The consumer-side driver: walk the calling crate (the one whose `build.rs`
/// runs) against `schema`, honoring its own settings. Known-illegal fails the
/// build; `warn` is a native `cargo:warning`; what is read is declared, so a
/// change to any input is a new build and never a stale one.
pub fn check(schema: &Schema) {
    println!("cargo:rerun-if-env-changed=CONFORMANCE");
    let root = match std::env::var_os("CARGO_MANIFEST_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => die("conformance: CARGO_MANIFEST_DIR is not set; call this from a build script"),
    };
    track(&root.join("Cargo.toml"));
    let config = match Config::read(&root) {
        Ok(config) => config,
        Err(e) => die(format!("conformance: {e}")),
    };
    if config.check == Check::Off {
        return;
    }
    let files = match config.files(&root) {
        Ok(files) => files,
        Err(e) => die(format!("conformance: {e}")),
    };
    for file in &files {
        track(file);
    }
    let report = match eval_files(schema, &files) {
        Ok(report) => report,
        Err(e) => die(format!("conformance `{}`: {e}", schema.name)),
    };
    if !report.ok() {
        let msg = format!("conformance `{}`:\n{}", schema.name, report.fail_summary());
        match config.check {
            Check::Error => die(msg),
            _ => warn(&msg),
        }
    }
    let undecided = report.undecided_summary();
    if config.cannot_tell == CannotTell::Warn && !undecided.is_empty() {
        warn(&format!("conformance `{}` could not decide:\n{undecided}", schema.name));
    }
}

fn track(path: &Path) {
    if let Some(p) = path.to_str() {
        println!("cargo:rerun-if-changed={p}");
    }
}

/// One `cargo:warning` per line: cargo drops embedded newlines.
fn warn(msg: &str) {
    for line in msg.lines() {
        println!("cargo:warning={line}");
    }
}

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("{msg}");
    std::process::exit(1);
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for ent in std::fs::read_dir(dir)? {
        let ent = ent?;
        let p = ent.path();
        if p.is_dir() {
            collect_rs(&p, out)?;
        } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(p.canonicalize().unwrap_or(p));
        }
    }
    Ok(())
}
