//! Finding the Cargo packages under a path, their source files, and which
//! framework preset applies.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use ignore::WalkBuilder;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Preset {
    /// Laravel for Rust: detected from a `laravel-rust` dependency.
    LaravelRust,
    None,
}

impl Preset {
    pub fn name(self) -> &'static str {
        match self {
            Preset::LaravelRust => "laravel-rust",
            Preset::None => "none",
        }
    }

    /// Directories whose files are repetitive on purpose and are skipped by
    /// duplicate detection (still checked for orphans).
    pub fn duplicate_excludes(self) -> &'static [&'static str] {
        match self {
            // One schema change per file, by design: every `create` migration
            // looks like every other one.
            Preset::LaravelRust => &["database/migrations"],
            Preset::None => &[],
        }
    }
}

#[derive(Debug, Clone)]
pub struct Package {
    pub name: String,
    pub dir: PathBuf,
    pub manifest: toml::Table,
    pub preset: Preset,
}

/// Every `.rs` file under `root`, sorted, honouring `.gitignore` and skipping
/// `target/` and hidden directories.
pub fn rust_files(root: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = WalkBuilder::new(root)
        .hidden(true)
        .git_ignore(true)
        .filter_entry(|e| e.file_name() != "target" && e.file_name() != "node_modules")
        .build()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .map(|e| e.into_path())
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .collect();
    files.sort();
    files
}

/// Every package (a `Cargo.toml` with a `[package]` table) under `root`.
pub fn packages(root: &Path) -> Result<Vec<Package>> {
    let mut manifests: Vec<PathBuf> = WalkBuilder::new(root)
        .hidden(true)
        .git_ignore(true)
        .filter_entry(|e| e.file_name() != "target" && e.file_name() != "node_modules")
        .build()
        .filter_map(|e| e.ok())
        .map(|e| e.into_path())
        .filter(|p| p.file_name().is_some_and(|n| n == "Cargo.toml"))
        .collect();
    manifests.sort();

    let mut out = Vec::new();
    for m in manifests {
        let text = fs::read_to_string(&m).with_context(|| format!("reading {}", m.display()))?;
        let Ok(manifest) = text.parse::<toml::Table>() else {
            eprintln!(
                "cargo-cpd: warning: could not parse {}, skipping",
                m.display()
            );
            continue;
        };
        let Some(pkg) = manifest.get("package").and_then(|p| p.as_table()) else {
            continue;
        };
        let name = pkg
            .get("name")
            .and_then(|n| n.as_str())
            .unwrap_or("?")
            .to_string();
        let preset = detect_preset(&manifest);
        out.push(Package {
            name,
            dir: m.parent().unwrap().to_path_buf(),
            manifest,
            preset,
        });
    }
    Ok(out)
}

fn detect_preset(manifest: &toml::Table) -> Preset {
    let has = |table: &str| {
        manifest
            .get(table)
            .and_then(|d| d.as_table())
            .is_some_and(|d| d.keys().any(|k| k == "laravel-rust" || k == "laravel"))
    };
    if has("dependencies") || has("dev-dependencies") {
        Preset::LaravelRust
    } else {
        Preset::None
    }
}

/// The package a file belongs to: the one with the deepest directory containing it.
pub fn owner<'a>(packages: &'a [Package], file: &Path) -> Option<&'a Package> {
    packages
        .iter()
        .filter(|p| file.starts_with(&p.dir))
        .max_by_key(|p| p.dir.components().count())
}
