//! Orphan files: `.rs` files no `mod` line reaches.
//!
//! Rust compiles only the modules a crate root declares. A file nobody declares
//! is skipped *without a warning*, and in Laravel for Rust that means every
//! `#[command]`, `#[listener]`, `#[job]` or `#[singleton]` in it silently never
//! registers. The compiler cannot report it; this can.
//!
//! The module tree is walked with the same forgiving lexer the clone detector
//! uses, so a file that does not parse still has its `mod` lines followed.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::lexer::{self, Kind, Token};
use crate::project::{self, Package};

#[derive(Debug, Clone, Serialize)]
pub struct OrphanFile {
    pub file: PathBuf,
    pub package: String,
    /// Where a `mod` line for it would most naturally go, if that file is reached.
    pub suggested_parent: Option<PathBuf>,
}

/// Crate roots Cargo compiles on its own, by its conventions and the manifest.
fn roots(pkg: &Package) -> Vec<PathBuf> {
    let d = &pkg.dir;
    let mut r = vec![
        d.join("src/lib.rs"),
        d.join("src/main.rs"),
        d.join("build.rs"),
    ];
    for dir in ["src/bin", "tests", "examples", "benches"] {
        if let Ok(entries) = fs::read_dir(d.join(dir)) {
            for e in entries.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "rs") {
                    r.push(p);
                } else if p.is_dir() {
                    r.push(p.join("main.rs"));
                }
            }
        }
    }
    let m = &pkg.manifest;
    let path_of = |v: &toml::Value| v.get("path").and_then(|p| p.as_str()).map(|p| d.join(p));
    if let Some(lib) = m.get("lib") {
        r.extend(path_of(lib));
    }
    for key in ["bin", "test", "example", "bench"] {
        if let Some(arr) = m.get(key).and_then(|v| v.as_array()) {
            r.extend(arr.iter().filter_map(path_of));
        }
    }
    if let Some(build) = m
        .get("package")
        .and_then(|p| p.get("build"))
        .and_then(|b| b.as_str())
    {
        r.push(d.join(build));
    }
    r.retain(|p| p.is_file());
    r.sort();
    r.dedup();
    r
}

/// The text inside a string literal token, without prefix, hashes or quotes.
fn literal(t: &Token) -> String {
    let s = t.text.trim_start_matches(['b', 'c', 'r']).trim_matches('#');
    s.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(s)
        .to_string()
}

fn strip_raw(s: &str) -> &str {
    s.strip_prefix("r#").unwrap_or(s)
}

struct Walker<'a> {
    pkg: &'a Package,
    reached: BTreeSet<PathBuf>,
}

impl Walker<'_> {
    fn visit(&mut self, file: &Path, is_root: bool) {
        let file = normalize(file);
        if !self.reached.insert(file.clone()) {
            return;
        }
        let Ok(src) = fs::read_to_string(&file) else {
            return;
        };
        let tokens = lexer::tokenize(&src);

        let dir = file.parent().unwrap().to_path_buf();
        let name = file.file_name().unwrap().to_string_lossy();
        let mod_rs = is_root || name == "mod.rs" || name == "lib.rs" || name == "main.rs";
        // Where `mod x;` looks for x.rs: beside a mod.rs-style file, or in a
        // directory named after a non-mod-rs file.
        let child_dir = if mod_rs {
            dir.clone()
        } else {
            dir.join(file.file_stem().unwrap())
        };

        // Inline `mod a { ... }` blocks nest the lookup directory.
        let mut inline: Vec<(String, usize)> = Vec::new();
        let mut depth = 0usize;
        let mut pending_path: Option<String> = None;

        let mut i = 0;
        while i < tokens.len() {
            let t = &tokens[i];
            let next = |k: usize| tokens.get(i + k);

            match t.text.as_str() {
                "{" => depth += 1,
                "}" => {
                    depth = depth.saturating_sub(1);
                    if inline.last().is_some_and(|(_, d)| *d == depth) {
                        inline.pop();
                    }
                    pending_path = None;
                }
                ";" => pending_path = None,
                // #[path = "..."]
                "#" if next(1).is_some_and(|x| x.text == "[")
                    && next(2).is_some_and(|x| x.text == "path")
                    && next(3).is_some_and(|x| x.text == "=")
                    && next(4).is_some_and(|x| x.kind == Kind::Str) =>
                {
                    pending_path = Some(literal(next(4).unwrap()));
                    i += 5;
                    continue;
                }
                "mod" if next(1).is_some_and(|x| x.kind == Kind::Ident) => {
                    let m = strip_raw(&next(1).unwrap().text).to_string();
                    let nested: PathBuf = inline.iter().map(|(n, _)| n.as_str()).collect();
                    match next(2).map(|x| x.text.as_str()) {
                        Some(";") => {
                            if let Some(p) = pending_path.take() {
                                // A path attribute outside inline blocks is relative to the
                                // file's own directory; inside them, to the nested directory.
                                let base = if inline.is_empty() {
                                    dir.clone()
                                } else {
                                    child_dir.join(&nested)
                                };
                                self.visit(&base.join(p), false);
                            } else {
                                let base = child_dir.join(&nested);
                                let flat = base.join(format!("{m}.rs"));
                                let deep = base.join(&m).join("mod.rs");
                                if flat.is_file() {
                                    self.visit(&flat, false);
                                } else if deep.is_file() {
                                    self.visit(&deep, false);
                                }
                            }
                            i += 3;
                            continue;
                        }
                        Some("{") => {
                            inline.push((m, depth));
                            depth += 1;
                            pending_path = None;
                            i += 3;
                            continue;
                        }
                        _ => {}
                    }
                }
                // Any macro whose string arguments name Rust sources: `include!`,
                // and Laravel's `migrations!("database/migrations")` /
                // `schema!("database/schema")`, which compile a whole directory.
                "!" if i > 0
                    && tokens[i - 1].kind == Kind::Ident
                    && next(1).is_some_and(|x| matches!(x.text.as_str(), "(" | "[" | "{")) =>
                {
                    let mut j = i + 2;
                    let mut d = 1usize;
                    while j < tokens.len() && d > 0 {
                        match tokens[j].text.as_str() {
                            "(" | "[" | "{" => d += 1,
                            ")" | "]" | "}" => d -= 1,
                            _ => {
                                if tokens[j].kind == Kind::Str {
                                    self.reach_literal(&dir, &literal(&tokens[j]));
                                }
                            }
                        }
                        j += 1;
                    }
                    i = j;
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
    }

    /// A string in a macro call that names a `.rs` file or a directory of them,
    /// relative to the calling file or to the package root.
    fn reach_literal(&mut self, dir: &Path, lit: &str) {
        if lit.is_empty() || lit.contains('\n') || lit.len() > 300 {
            return;
        }
        for base in [dir.to_path_buf(), self.pkg.dir.clone()] {
            let p = base.join(lit);
            if p.is_file() && p.extension().is_some_and(|x| x == "rs") {
                self.visit(&p, true);
                return;
            }
            if p.is_dir()
                && p.starts_with(&self.pkg.dir)
                && !lit.trim_matches(['.', '/']).is_empty()
            {
                for f in project::rust_files(&p) {
                    self.visit(&f, true);
                }
                return;
            }
        }
    }
}

/// Collapse `a/b/../c` without touching the filesystem.
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// Orphan files, and the set of files the module tree does reach.
pub fn find_with_reached(
    packages: &[Package],
    files: &[PathBuf],
) -> (Vec<OrphanFile>, BTreeSet<PathBuf>) {
    let mut reached = BTreeSet::new();
    for pkg in packages {
        let mut w = Walker {
            pkg,
            reached: BTreeSet::new(),
        };
        for root in roots(pkg) {
            w.visit(&root, true);
        }
        reached.extend(w.reached);
    }

    let mut out = Vec::new();
    for f in files {
        let f = normalize(f);
        if reached.contains(&f) {
            continue;
        }
        let Some(pkg) = project::owner(packages, &f) else {
            continue;
        };
        out.push(OrphanFile {
            suggested_parent: suggest_parent(&f, &reached),
            package: pkg.name.clone(),
            file: f,
        });
    }
    (out, reached)
}

pub fn find(packages: &[Package], files: &[PathBuf]) -> Vec<OrphanFile> {
    find_with_reached(packages, files).0
}

/// The reached file whose `mod` line would declare `file`: `dir/mod.rs`, the
/// sibling `dir.rs`, or the crate root when the file sits in `src/`.
fn suggest_parent(file: &Path, reached: &BTreeSet<PathBuf>) -> Option<PathBuf> {
    let mut dir = file.parent()?.to_path_buf();
    if file.file_name().is_some_and(|n| n == "mod.rs") {
        dir = dir.parent()?.to_path_buf();
    }
    let mut candidates = vec![dir.join("mod.rs"), dir.with_extension("rs")];
    if dir.file_name().is_some_and(|n| n == "src") {
        candidates.insert(0, dir.join("lib.rs"));
        candidates.insert(1, dir.join("main.rs"));
    }
    candidates.into_iter().find(|c| reached.contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, body: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    #[test]
    fn finds_undeclared_files_and_follows_every_declaration_form() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        write(
            r,
            "Cargo.toml",
            "[package]\nname = \"demo\"\n[dependencies]\nlaravel-rust = \"0.1\"\n",
        );
        write(
            r,
            "src/lib.rs",
            "pub mod jobs;\nmod nested { pub mod inner; }\n#[path = \"../database/seeders/mod.rs\"]\npub mod seeders;\n\
             fn m() { laravel::db::migrations!(\"database/migrations\"); }\n",
        );
        write(r, "src/jobs/mod.rs", "mod send_welcome_email;\n");
        write(
            r,
            "src/jobs/send_welcome_email.rs",
            "#[job] pub struct SendWelcomeEmail;\n",
        );
        write(r, "src/jobs/forgotten.rs", "#[job] pub struct Forgotten;\n");
        write(r, "src/nested/inner.rs", "");
        write(r, "database/seeders/mod.rs", "mod users;\n");
        write(r, "database/seeders/users.rs", "");
        write(r, "database/migrations/0001_create_users.rs", "");
        write(r, "tests/api.rs", "");

        let pkgs = project::packages(r).unwrap();
        assert_eq!(pkgs[0].preset, project::Preset::LaravelRust);
        let orphans = find(&pkgs, &project::rust_files(r));
        let names: Vec<_> = orphans
            .iter()
            .map(|o| o.file.strip_prefix(r).unwrap().to_path_buf())
            .collect();
        assert_eq!(names, [PathBuf::from("src/jobs/forgotten.rs")]);
        assert_eq!(
            orphans[0].suggested_parent.as_deref(),
            Some(r.join("src/jobs/mod.rs").as_path())
        );
    }
}
