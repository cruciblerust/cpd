//! cargo-cpd: copy/paste and orphan detection for Rust, with a first-class
//! Laravel for Rust preset.
//!
//! The headless core is [`scan`]: given a path and options it returns a
//! [`report::Report`] and does no printing, so the CLI, tests and any embedder
//! share one definition of a finding.

pub mod detect;
pub mod handlers;
pub mod lexer;
pub mod normalize;
pub mod orphans;
pub mod project;
pub mod report;
pub mod shape;
pub mod skill;
pub mod suppress;
pub mod tokenbag;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rayon::prelude::*;

use detect::{Config, Detector, Interner};
use lexer::Token;
use normalize::Normalizer;
use project::Preset;
use report::{Report, Settings, Summary};
use suppress::Marks;

#[derive(Debug, Clone)]
pub struct Options {
    pub min_lines: u32,
    pub min_tokens: usize,
    pub raw: bool,
    /// Also look for reordered clones (TokenBag).
    pub reordered: bool,
    /// How much of two function bodies must overlap to be a reordered clone.
    pub min_similarity: f64,
    pub orphans: bool,
    /// Path prefixes (relative to the root) to leave out of duplicate detection.
    pub exclude: Vec<String>,
    /// Apply each package's detected preset (e.g. skip Laravel migrations).
    pub presets: bool,
    /// Report clones made only of short methods (builders, accessors) too.
    pub show_boilerplate: bool,
    /// Only report findings that touch these files (absolute paths): a clone
    /// with an occurrence in one, an orphan that is one or whose parent is one.
    pub changed: Option<Vec<PathBuf>>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            min_lines: 5,
            min_tokens: 100,
            raw: false,
            reordered: true,
            min_similarity: 0.7,
            orphans: true,
            exclude: Vec::new(),
            presets: true,
            show_boilerplate: false,
            changed: None,
        }
    }
}

/// One source file, read and lexed once, shared by every pass.
struct Source {
    path: PathBuf,
    text: String,
    tokens: Vec<Token>,
    marks: Marks,
    shape: shape::Shape,
}

pub fn scan(root: &Path, opts: &Options) -> Result<Report> {
    let root =
        fs::canonicalize(root).with_context(|| format!("no such path: {}", root.display()))?;
    let packages = project::packages(&root)?;
    let files = project::rust_files(&root);

    // Reading and lexing is per-file work, so it runs in parallel. Every pass
    // after it depends on file order and runs over the sorted list.
    let sources: Vec<Source> = files
        .par_iter()
        .filter_map(|f| match fs::read_to_string(f) {
            Ok(text) => {
                let tokens = lexer::tokenize(&text);
                let marks = suppress::scan(&text, &tokens);
                let shape = shape::scan(f, &tokens);
                Some(Source {
                    path: f.clone(),
                    text,
                    tokens,
                    marks,
                    shape,
                })
            }
            Err(e) => {
                eprintln!("cargo-cpd: warning: cannot read {}: {e}", f.display());
                None
            }
        })
        .collect();
    let by_path: HashMap<&Path, &Source> = sources.iter().map(|s| (s.path.as_path(), s)).collect();

    let excluded = |f: &Path| {
        let rel = f.strip_prefix(&root).unwrap_or(f);
        if opts.exclude.iter().any(|e| rel.starts_with(e)) {
            return true;
        }
        opts.presets
            && project::owner(&packages, f).is_some_and(|p| {
                let in_pkg = f.strip_prefix(&p.dir).unwrap_or(f);
                p.preset
                    .duplicate_excludes()
                    .iter()
                    .any(|e| in_pkg.starts_with(e))
            })
    };
    let scanned: Vec<&Source> = sources.iter().filter(|s| !excluded(&s.path)).collect();

    // Exact and renamed clones.
    let mut interner = Interner::default();
    let norm = Normalizer { raw: opts.raw };
    let streams: Vec<_> = scanned
        .iter()
        .map(|s| detect::from_tokens(s.path.clone(), &s.tokens, &s.text, norm, &mut interner))
        .collect();
    let mut detector = Detector::new(Config {
        min_tokens: opts.min_tokens,
        min_lines: opts.min_lines,
    });
    for i in 0..streams.len() {
        detector.scan(&streams, i);
    }
    let mut clones = detector.finish(&streams);

    // Reordered clones.
    if opts.reordered {
        let input: Vec<_> = scanned
            .iter()
            .map(|s| (s.path.as_path(), s.tokens.as_slice()))
            .collect();
        let reordered = tokenbag::detect(
            &input,
            tokenbag::Config {
                min_tokens: opts.min_tokens,
                min_similarity: opts.min_similarity,
            },
        );
        clones = tokenbag::merge(clones, reordered);
    }

    // Suppressions: drop marked occurrences; a clone needs two places left.
    let mut suppressed = 0usize;
    clones.retain_mut(|c| {
        let before = c.occurrences.len();
        c.occurrences.retain(|o| {
            !by_path
                .get(o.file.as_path())
                .is_some_and(|s| s.marks.is_ignored(o.start_line, o.end_line))
        });
        if c.occurrences.len() < before {
            suppressed += 1;
        }
        c.occurrences.len() >= 2
    });

    // A clone whose every occurrence lies (mostly) inside an occurrence of a larger
    // clone is a coarser reading of a finding already reported.
    clones = drop_contained(clones);

    // Rust-aware rules on top of the token engines.
    let shape_of = |p: &Path| by_path.get(p).map(|s| &s.shape);
    let stream_of: HashMap<&Path, &detect::FileTokens> =
        streams.iter().map(|t| (t.path.as_path(), t)).collect();
    let raw = |o: &detect::Fragment| -> Vec<&Token> {
        by_path
            .get(o.file.as_path())
            .map(|s| {
                s.tokens
                    .iter()
                    .filter(|t| t.line >= o.start_line && t.line <= o.end_line)
                    .collect()
            })
            .unwrap_or_default()
    };
    let periodic = |o: &detect::Fragment| {
        stream_of.get(o.file.as_path()).is_some_and(|t| {
            let ids: Vec<u32> = t
                .ids
                .iter()
                .zip(&t.real_lines)
                .filter(|&(_, &l)| l >= o.start_line && l <= o.end_line)
                .map(|(&id, _)| id)
                .collect();
            shape::is_periodic(&ids)
        })
    };
    let mut boilerplate = 0usize;
    clones.retain_mut(|c| {
        let all = |f: &dyn Fn(&shape::Shape, u32, u32) -> bool| {
            c.occurrences
                .iter()
                .all(|o| shape_of(&o.file).is_some_and(|s| f(s, o.start_line, o.end_line)))
        };
        let test = all(&|s, a, b| s.is_test(a, b));
        let short = all(&|s, a, b| s.is_short_method_run(a, b));
        // A list that matches another list only in shape (different names in
        // the same syntax) is not a copy.
        let first = &c.occurrences[0];
        let list = c.kind == detect::CloneKind::Exact
            && c.occurrences.iter().all(&periodic)
            && c.occurrences[1..]
                .iter()
                .all(|o| shape::name_similarity(&raw(first), &raw(o)) < 0.5);
        c.test = test;
        if short || list {
            boilerplate += 1;
            return opts.show_boilerplate;
        }
        true
    });
    // Consistent renaming: does each name on one side stand for one name on
    // the other? Measured on the exact token spans the engine matched.
    for c in clones
        .iter_mut()
        .filter(|c| c.kind == detect::CloneKind::Exact)
    {
        let tokens_of = |o: &detect::Fragment| -> Option<Vec<&Token>> {
            let (start, count) = o.span?;
            let s = by_path.get(o.file.as_path())?;
            let t = stream_of.get(o.file.as_path())?;
            (start..start + count)
                .map(|k| t.source_index.get(k).and_then(|&i| s.tokens.get(i)))
                .collect()
        };
        let Some(first) = tokens_of(&c.occurrences[0]) else {
            continue;
        };
        c.divergence = c.occurrences[1..]
            .iter()
            .filter_map(|o| shape::divergence(&first, &tokens_of(o)?))
            .reduce(f64::max);
    }

    // Names that map to each other at random (`x = x + x` against
    // `d = a + b`) mean the spans share a shape, not an origin.
    let before = clones.len();
    clones.retain(|c| c.divergence.is_none_or(|d| d <= 0.5));
    let coincidental = before - clones.len();

    // Source clones first: they are the ones worth acting on.
    clones.sort_by(|a, b| {
        a.test
            .cmp(&b.test)
            .then(b.lines.cmp(&a.lines))
            .then_with(|| a.occurrences.cmp(&b.occurrences))
    });

    // Orphans: undeclared files, then (Laravel for Rust) handlers no route uses.
    let mut orphan_files = Vec::new();
    let mut orphan_handlers = Vec::new();
    if opts.orphans {
        let (found, reached) = orphans::find_with_reached(&packages, &files);
        for o in found {
            if by_path
                .get(o.file.as_path())
                .is_some_and(|s| s.marks.keep_file)
            {
                suppressed += 1;
            } else {
                orphan_files.push(o);
            }
        }
        if opts.presets {
            for pkg in packages.iter().filter(|p| p.preset == Preset::LaravelRust) {
                let in_pkg: Vec<handlers::Source> = sources
                    .iter()
                    .filter(|s| reached.contains(&s.path))
                    .filter(|s| {
                        project::owner(&packages, &s.path).is_some_and(|o| o.dir == pkg.dir)
                    })
                    .map(|s| handlers::Source {
                        path: &s.path,
                        tokens: &s.tokens,
                        marks: &s.marks,
                    })
                    .collect();
                orphan_handlers.extend(handlers::find(&pkg.dir, &in_pkg));
            }
        }
    }

    if let Some(changed) = &opts.changed {
        let hit = |p: &Path| changed.iter().any(|c| c == p);
        let routes_changed = changed
            .iter()
            .any(|c| c.components().any(|x| x.as_os_str() == "routes"));
        clones.retain(|c| c.occurrences.iter().any(|o| hit(&o.file)));
        orphan_files.retain(|o| hit(&o.file) || o.suggested_parent.as_deref().is_some_and(hit));
        orphan_handlers.retain(|h| routes_changed || hit(&h.file));
    }

    let lines: u64 = streams.iter().map(|t| t.total_lines as u64).sum();
    let duplicated = report::duplicated_lines(&clones);
    let mut presets: Vec<&'static str> = packages.iter().map(|p| p.preset.name()).collect();
    presets.sort();
    presets.dedup();
    if presets.is_empty() {
        presets.push("none");
    }

    let mut report = Report {
        schema_version: report::SCHEMA_VERSION,
        tool: "cargo-cpd",
        version: env!("CARGO_PKG_VERSION"),
        root,
        presets,
        settings: Settings {
            min_lines: opts.min_lines,
            min_tokens: opts.min_tokens,
            raw: opts.raw,
            reordered: opts.reordered,
            min_similarity: opts.min_similarity,
            orphans: opts.orphans,
            show_boilerplate: opts.show_boilerplate,
            changed_only: opts.changed.is_some(),
        },
        summary: Summary {
            files: streams.len(),
            lines,
            duplicated_lines: duplicated,
            duplicated_percent: if lines == 0 {
                0.0
            } else {
                (duplicated as f64 * 10000.0 / lines as f64).round() / 100.0
            },
            clones: clones.len(),
            reordered_clones: clones
                .iter()
                .filter(|c| c.kind == detect::CloneKind::Reordered)
                .count(),
            orphan_files: orphan_files.len(),
            orphan_handlers: orphan_handlers.len(),
            suppressed,
            boilerplate,
            coincidental,
            test_clones: clones.iter().filter(|c| c.test).count(),
        },
        clones,
        orphan_files,
        orphan_handlers,
    };
    report.relativize();
    Ok(report)
}

fn drop_contained(clones: Vec<detect::Clone>) -> Vec<detect::Clone> {
    // Mostly inside: at least 80% of `a`'s lines fall within `b`. The two
    // engines and the run boundaries can disagree on a line at either end.
    let inside = |a: &detect::Fragment, b: &detect::Fragment| {
        let shared = a.end_line.min(b.end_line) as i64 - a.start_line.max(b.start_line) as i64 + 1;
        let len = (a.end_line - a.start_line + 1) as i64;
        a.file == b.file && shared * 5 >= len * 4
    };
    let covered = |i: usize| {
        let c = &clones[i];
        clones.iter().enumerate().any(|(j, d)| {
            j != i
                && (d.tokens, d.lines, std::cmp::Reverse(j))
                    > (c.tokens, c.lines, std::cmp::Reverse(i))
                && c.occurrences
                    .iter()
                    .all(|o| d.occurrences.iter().any(|p| inside(o, p)))
        })
    };
    let keep: Vec<bool> = (0..clones.len()).map(|i| !covered(i)).collect();
    clones
        .into_iter()
        .zip(keep)
        .filter_map(|(c, k)| k.then_some(c))
        .collect()
}
