//! Output formats: `text` for people, `agent` for coding agents (one finding per
//! line, each with the action to take), and `json` with a versioned schema for
//! tools.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::detect::{Clone, CloneKind};
use crate::handlers::OrphanHandler;
use crate::orphans::OrphanFile;

/// Bump when a field is renamed or removed; adding fields does not bump it.
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Serialize)]
pub struct Summary {
    pub files: usize,
    pub lines: u64,
    pub duplicated_lines: u64,
    pub duplicated_percent: f64,
    pub clones: usize,
    pub reordered_clones: usize,
    pub orphan_files: usize,
    pub orphan_handlers: usize,
    /// Findings hidden by `cpd:ignore` / `cpd:keep` comments.
    pub suppressed: usize,
    /// Clones made only of short methods (builders, accessors), not listed
    /// unless `--show-boilerplate`.
    pub boilerplate: usize,
    /// Exact matches dropped because their names do not form a consistent
    /// renaming: the code shares a shape, not an origin.
    pub coincidental: usize,
    /// Clones whose every occurrence is test code.
    pub test_clones: usize,
}

#[derive(Debug, Serialize)]
pub struct Settings {
    pub min_lines: u32,
    pub min_tokens: usize,
    pub raw: bool,
    pub reordered: bool,
    pub min_similarity: f64,
    pub orphans: bool,
    pub show_boilerplate: bool,
    /// Findings were limited to changed files (`--changed`).
    pub changed_only: bool,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub tool: &'static str,
    pub version: &'static str,
    pub root: PathBuf,
    pub presets: Vec<&'static str>,
    pub settings: Settings,
    pub summary: Summary,
    pub clones: Vec<Clone>,
    pub orphan_files: Vec<OrphanFile>,
    pub orphan_handlers: Vec<OrphanHandler>,
}

pub fn duplicated_lines(clones: &[Clone]) -> u64 {
    let mut per_file: BTreeMap<&Path, BTreeSet<u32>> = BTreeMap::new();
    for c in clones {
        for o in &c.occurrences {
            per_file
                .entry(&o.file)
                .or_default()
                .extend(o.start_line..=o.end_line);
        }
    }
    per_file.values().map(|s| s.len() as u64).sum()
}

impl Report {
    /// Paths relative to the scan root, so output is stable across machines.
    pub fn relativize(&mut self) {
        let root = self.root.clone();
        let rel = |p: &mut PathBuf| {
            if let Ok(r) = p.strip_prefix(&root) {
                *p = r.to_path_buf();
            }
        };
        for c in &mut self.clones {
            for o in &mut c.occurrences {
                rel(&mut o.file);
            }
        }
        for o in &mut self.orphan_files {
            rel(&mut o.file);
            if let Some(p) = &mut o.suggested_parent {
                rel(p);
            }
        }
        for h in &mut self.orphan_handlers {
            rel(&mut h.file);
        }
    }

    pub fn has_findings(&self) -> bool {
        !self.clones.is_empty() || !self.orphan_files.is_empty() || !self.orphan_handlers.is_empty()
    }

    pub fn text(&self) -> String {
        let mut s = format!(
            "cargo-cpd {} (preset: {})\n\n",
            self.version,
            self.presets.join(", ")
        );
        if self.clones.is_empty() {
            s.push_str("No clones found.\n");
        } else {
            s.push_str(&format!(
                "Found {}:\n\n",
                plural(self.clones.len(), "clone", "clones")
            ));
            for c in &self.clones {
                let mut kind = String::new();
                if c.kind == CloneKind::Reordered {
                    kind.push_str(", edited or reordered");
                }
                if c.test {
                    kind.push_str(", test code");
                }
                s.push_str(&format!(
                    "  - {} lines, {} tokens{kind}\n",
                    c.lines, c.tokens
                ));
                for o in &c.occurrences {
                    s.push_str(&format!(
                        "      {}:{}-{}\n",
                        o.file.display(),
                        o.start_line,
                        o.end_line
                    ));
                }
                s.push('\n');
            }
        }
        if self.settings.orphans {
            if self.orphan_files.is_empty() {
                s.push_str("\nNo orphan files found.\n");
            } else {
                s.push_str(&format!(
                    "\nFound {} (Rust never compiles a file no `mod` line declares):\n\n",
                    plural(self.orphan_files.len(), "orphan file", "orphan files")
                ));
                for o in &self.orphan_files {
                    match &o.suggested_parent {
                        Some(p) => s.push_str(&format!(
                            "  - {}  → declare it in {} or delete it\n",
                            o.file.display(),
                            p.display()
                        )),
                        None => s.push_str(&format!("  - {}\n", o.file.display())),
                    }
                }
            }
        }
        if !self.orphan_handlers.is_empty() {
            s.push_str(&format!(
                "\nFound {} no route uses:\n\n",
                plural(self.orphan_handlers.len(), "handler", "handlers")
            ));
            for h in &self.orphan_handlers {
                s.push_str(&format!(
                    "  - {}  ({}:{})\n",
                    h.handler,
                    h.file.display(),
                    h.line
                ));
            }
        }
        let m = &self.summary;
        if m.suppressed > 0 {
            s.push_str(&format!(
                "\n{} findings suppressed by cpd: comments.\n",
                m.suppressed
            ));
        }
        if m.boilerplate > 0 && !self.settings.show_boilerplate {
            s.push_str(&format!(
                "\n{} runs of short methods (builders, accessors) not listed; see them with --show-boilerplate.\n",
                m.boilerplate
            ));
        }
        s.push_str(&format!(
            "\n{:.2}% duplicated lines out of {} total lines in {} files.\n",
            m.duplicated_percent, m.lines, m.files
        ));
        s
    }

    /// One finding per line, `KIND key=value ...`, with the action to take, then
    /// a SUMMARY line. Designed to be cheap in an agent's context window.
    pub fn agent(&self) -> String {
        let mut s = String::new();
        for c in &self.clones {
            let spans: Vec<String> = c
                .occurrences
                .iter()
                .map(|o| format!("{}:{}-{}", o.file.display(), o.start_line, o.end_line))
                .collect();
            let (kind, action) = match c.kind {
                CloneKind::Exact => (
                    "exact",
                    "extract the shared code into one function or module and call it from every location",
                ),
                CloneKind::Reordered => (
                    "reordered",
                    "the bodies hold mostly the same code, with statements edited or moved: check whether one is a stale copy of the other, then share one implementation",
                ),
            };
            s.push_str(&format!(
                "CLONE kind={kind} scope={}{} lines={} tokens={} at={} action=\"{action}\"\n",
                if c.test { "test" } else { "src" },
                c.divergence
                    .map(|d| format!(" renamed={d:.2}"))
                    .unwrap_or_default(),
                c.lines,
                c.tokens,
                spans.join(",")
            ));
        }
        for o in &self.orphan_files {
            let action = match &o.suggested_parent {
                Some(p) => format!(
                    "add `mod {};` to {} if the file is still needed, otherwise delete it",
                    module_name(&o.file),
                    p.display()
                ),
                None => "declare it with a `mod` line or delete it".to_string(),
            };
            s.push_str(&format!(
                "ORPHAN_FILE file={} reason=\"no mod line declares it; Rust skips it without a warning\" action=\"{}\"\n",
                o.file.display(),
                action
            ));
        }
        for h in &self.orphan_handlers {
            s.push_str(&format!(
                "ORPHAN_HANDLER handler={} at={}:{} reason=\"no route, resource! or use refers to it\" action=\"register a route for it if it is still needed, otherwise delete it\"\n",
                h.handler,
                h.file.display(),
                h.line
            ));
        }
        let m = &self.summary;
        s.push_str(&format!(
            "SUMMARY clones={} test_clones={} boilerplate={} orphan_files={} orphan_handlers={} suppressed={} duplicated_percent={:.2} files={} lines={} status={}\n",
            m.clones,
            m.test_clones,
            m.boilerplate,
            m.orphan_files,
            m.orphan_handlers,
            m.suppressed,
            m.duplicated_percent,
            m.files,
            m.lines,
            if self.has_findings() { "fail" } else { "pass" }
        ));
        s
    }
}

fn module_name(file: &Path) -> String {
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if stem == "mod" {
        file.parent()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or(stem)
    } else {
        stem
    }
}

/// "1 clone", "2 clones".
fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}
