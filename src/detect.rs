//! Exact and renamed clone detection (Type-1/Type-2) by Rabin-Karp.
//!
//! A port of phpcpd-next's `DefaultStrategy`. Slide a window of `min_tokens`
//! normalized tokens across each file, against a table of every window seen in
//! earlier files. A *run* of consecutive windows that are already in the table is
//! one duplicated fragment, not `min_tokens` overlapping ones, so a run opens at
//! the first matching window and closes at the first that does not. Only windows
//! that closed no run go into the table: the first occurrence of a fragment is
//! the one later occurrences are reported against.
//!
//! The scan depends on file order by construction, so the caller must hand files
//! over sorted. That keeps the result deterministic.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::Serialize;

use crate::lexer;
use crate::normalize::Normalizer;

/// Polynomial rolling hash modulo the Mersenne prime 2^61 - 1. A prime modulus
/// avoids the structured collisions a power-of-two modulus allows.
const MOD: u64 = (1 << 61) - 1;
const BASE: u64 = 1_000_003;

fn mulmod(a: u64, b: u64) -> u64 {
    let p = (a as u128) * (b as u128);
    let lo = (p as u64) & MOD;
    let hi = (p >> 61) as u64;
    let s = lo + hi;
    if s >= MOD { s - MOD } else { s }
}

fn addmod(a: u64, b: u64) -> u64 {
    let s = a + b;
    if s >= MOD { s - MOD } else { s }
}

#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub min_tokens: usize,
    pub min_lines: u32,
}

/// One file's token stream as the scanner wants it.
#[derive(Debug)]
pub struct FileTokens {
    pub path: PathBuf,
    /// Interned normalized tokens.
    pub ids: Vec<u32>,
    /// Count of distinct source lines holding a token, up to and including this one:
    /// how many lines of *code* a span covers, comments and blank lines excluded.
    pub code_lines: Vec<u32>,
    /// The line each token is actually on, for reporting.
    pub real_lines: Vec<u32>,
    /// For each scanned token, its index in the file's full token list (imports
    /// are left out of the scan, so the two differ).
    pub source_index: Vec<usize>,
    pub total_lines: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Fragment {
    pub file: PathBuf,
    pub start_line: u32,
    pub end_line: u32,
    /// The exact token span (first index, count), when the engine knows it.
    #[serde(skip)]
    pub span: Option<(usize, usize)>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum CloneKind {
    /// The same tokens in the same order (identifiers and literals may be renamed).
    Exact,
    /// The same material with statements rearranged (TokenBag).
    Reordered,
}

#[derive(Debug, Clone, Serialize)]
pub struct Clone {
    pub kind: CloneKind,
    /// Every occurrence is test code (`tests/`, `#[cfg(test)]`, `#[test]` functions).
    pub test: bool,
    /// Largest fraction of identifier positions that break a consistent renaming
    /// between the first occurrence and another (0 = a clean rename).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub divergence: Option<f64>,
    pub lines: u32,
    pub tokens: usize,
    /// Every place the fragment occurs; the first is the earliest by file order.
    pub occurrences: Vec<Fragment>,
}

#[derive(Default)]
pub struct Interner {
    map: HashMap<String, u32>,
}

impl Interner {
    pub fn id(&mut self, s: &str) -> u32 {
        if let Some(&id) = self.map.get(s) {
            return id;
        }
        let id = self.map.len() as u32 + 1;
        self.map.insert(s.to_string(), id);
        id
    }
}

pub fn tokenize_file(
    path: PathBuf,
    src: &str,
    norm: Normalizer,
    interner: &mut Interner,
) -> FileTokens {
    from_tokens(path, &lexer::tokenize(src), src, norm, interner)
}

pub fn from_tokens(
    path: PathBuf,
    tokens: &[lexer::Token],
    src: &str,
    norm: Normalizer,
    interner: &mut Interner,
) -> FileTokens {
    let mut ids = Vec::with_capacity(tokens.len());
    let mut code_lines = Vec::with_capacity(tokens.len());
    let mut real_lines = Vec::with_capacity(tokens.len());
    let mut source_index = Vec::with_capacity(tokens.len());
    let mut code = 0u32;
    let mut prev_line = 0u32;
    let imports = import_mask(tokens);
    for (i, t) in tokens.iter().enumerate() {
        if imports[i] {
            continue;
        }
        source_index.push(i);
        if t.line != prev_line {
            code += 1;
            prev_line = t.line;
        }
        ids.push(interner.id(norm.normalize(t)));
        code_lines.push(code);
        real_lines.push(t.line);
    }
    let total_lines = src.lines().count() as u32;
    FileTokens {
        path,
        ids,
        code_lines,
        real_lines,
        source_index,
        total_lines,
    }
}

/// Tokens of `use` declarations (with their `pub`/`pub(crate)` and the
/// attributes in front of them). An import list is never a clone worth
/// reporting, and in Rust re-export lists are long and alike across crates.
pub fn import_mask(tokens: &[lexer::Token]) -> Vec<bool> {
    let mut mask = vec![false; tokens.len()];
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i].text == "use" {
            // Walk back over `pub`, `pub(crate)` and `#[...]` attributes.
            let mut s = i;
            loop {
                if s >= 1 && tokens[s - 1].text == "pub" {
                    s -= 1;
                } else if s >= 4
                    && tokens[s - 1].text == ")"
                    && tokens[s - 3].text == "("
                    && tokens[s - 4].text == "pub"
                {
                    s -= 4;
                } else if s >= 1 && tokens[s - 1].text == "]" {
                    let mut j = s - 1;
                    let mut depth = 0usize;
                    loop {
                        match tokens[j].text.as_str() {
                            "]" => depth += 1,
                            "[" => depth -= 1,
                            _ => {}
                        }
                        if depth == 0 || j == 0 {
                            break;
                        }
                        j -= 1;
                    }
                    if j >= 1 && tokens[j].text == "[" && tokens[j - 1].text == "#" {
                        s = j - 1;
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            let starts_item =
                s == 0 || matches!(tokens[s - 1].text.as_str(), ";" | "{" | "}" | "]");
            if !starts_item {
                i += 1;
                continue;
            }
            let mut e = i;
            while e < tokens.len() && tokens[e].text != ";" {
                e += 1;
            }
            for m in &mut mask[s..=e.min(tokens.len() - 1)] {
                *m = true;
            }
            i = e + 1;
            continue;
        }
        i += 1;
    }
    mask
}

struct Found {
    first_file: usize,
    first_start: u32,
    first_end: Option<u32>,
    first_token: Option<usize>,
    file: usize,
    token: usize,
    start: u32,
    end: u32,
    lines: u32,
    tokens: usize,
}

/// Earlier occurrences kept per window, to pair a run with its best match.
const MAX_CANDIDATES: usize = 32;

pub struct Detector {
    cfg: Config,
    /// window hash -> (file index, real line, token index) of its occurrences
    /// so far, first one first.
    hashes: HashMap<u64, Vec<(usize, u32, usize)>>,
    found: Vec<Found>,
}

impl Detector {
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg,
            hashes: HashMap::new(),
            found: Vec::new(),
        }
    }

    fn keys(&self, ids: &[u32]) -> Vec<u64> {
        let k = self.cfg.min_tokens;
        if ids.len() < k {
            return Vec::new();
        }
        let mut pow = 1u64; // BASE^(k-1)
        for _ in 1..k {
            pow = mulmod(pow, BASE);
        }
        let mut h = 0u64;
        for &id in &ids[..k] {
            h = addmod(mulmod(h, BASE), id as u64);
        }
        let mut keys = Vec::with_capacity(ids.len() - k + 1);
        keys.push(h);
        for i in k..ids.len() {
            let out = mulmod(ids[i - k] as u64, pow);
            h = addmod(h, MOD - out);
            h = addmod(mulmod(h, BASE), ids[i] as u64);
            keys.push(h);
        }
        keys
    }

    /// Scan file `fi` of `files` against every file scanned before it.
    pub fn scan(&mut self, files: &[FileTokens], fi: usize) {
        let t = &files[fi];
        let keys = self.keys(&t.ids);
        if keys.is_empty() {
            return;
        }
        // A run: consecutive windows that each occurred somewhere before.
        let mut run: Option<usize> = None;
        for (at, &hash) in keys.iter().enumerate() {
            if let Some(seen) = self.hashes.get_mut(&hash) {
                run.get_or_insert(at);
                if seen.len() < MAX_CANDIDATES {
                    seen.push((fi, t.real_lines[at], at));
                }
                continue;
            }
            if let Some(start) = run.take() {
                self.record(files, fi, &keys, start, at);
            }
            self.hashes.insert(hash, vec![(fi, t.real_lines[at], at)]);
        }
        if let Some(start) = run.take() {
            self.record(files, fi, &keys, start, keys.len());
        }
    }

    /// Record the fragments a closed run holds. The run's windows start at
    /// `start..ended_at`. Its windows each occurred somewhere before, but not
    /// necessarily all at one place, so the run is cut into pieces: each piece
    /// is paired with the earlier occurrence of its first window that matches
    /// it longest, and keeps only the tokens that really match there. Every
    /// reported location is then the same code, token for token.
    fn record(
        &mut self,
        files: &[FileTokens],
        fi: usize,
        keys: &[u64],
        start: usize,
        ended_at: usize,
    ) {
        let k = self.cfg.min_tokens;
        let t = &files[fi];
        let run_end = ended_at + k - 2; // last token of the last window
        let mut pos = start;
        while pos < ended_at {
            let mut best: Option<((usize, u32, usize), usize)> = None;
            for &(cf, cl, ct) in &self.hashes[&keys[pos]] {
                let mut last_token = run_end;
                if cf == fi {
                    if ct >= pos {
                        continue;
                    }
                    // A fragment repeated back-to-back in one file must not overlap itself.
                    last_token = last_token.min(pos + (pos - ct) - 1);
                }
                let other = &files[cf];
                let matched = (0..last_token + 1 - pos)
                    .take_while(|&j| other.ids.get(ct + j) == Some(&t.ids[pos + j]))
                    .count();
                if best.is_none_or(|(_, m)| matched > m) {
                    best = Some(((cf, cl, ct), matched));
                }
            }
            let Some(((first_file, first_line, first_token), matched)) =
                best.filter(|&(_, m)| m >= k)
            else {
                pos += 1;
                continue;
            };
            self.push(
                files,
                fi,
                pos,
                (first_file, first_line, first_token),
                matched,
            );
            pos += matched;
        }
    }

    fn push(
        &mut self,
        files: &[FileTokens],
        fi: usize,
        pos: usize,
        first: (usize, u32, usize),
        count: usize,
    ) {
        let (first_file, first_line, first_token) = first;
        let t = &files[fi];
        let last_token = pos + count - 1;
        let start_line = t.real_lines[pos];
        if t.code_lines[last_token] + 1 - t.code_lines[pos] < self.cfg.min_lines {
            return;
        }
        if first_file == fi && first_line == start_line {
            return;
        }
        self.found.push(Found {
            first_file,
            first_start: first_line,
            first_end: Some(files[first_file].real_lines[first_token + count - 1]),
            first_token: Some(first_token),
            file: fi,
            token: pos,
            start: start_line,
            end: t.real_lines[last_token],
            lines: t.real_lines[last_token] + 1 - start_line,
            tokens: count,
        });
    }

    /// Group pairwise findings into clones with every occurrence listed.
    pub fn finish(self, files: &[FileTokens]) -> Vec<Clone> {
        let mut groups: HashMap<(usize, u32, usize), Clone> = HashMap::new();
        for f in self.found {
            let first_end = f.first_end.unwrap_or(f.first_start + f.lines - 1);
            let entry = groups
                .entry((f.first_file, f.first_start, f.tokens))
                .or_insert_with(|| Clone {
                    kind: CloneKind::Exact,
                    test: false,
                    divergence: None,
                    lines: f.lines,
                    tokens: f.tokens,
                    occurrences: vec![Fragment {
                        file: files[f.first_file].path.clone(),
                        start_line: f.first_start,
                        end_line: first_end,
                        span: f.first_token.map(|t| (t, f.tokens)),
                    }],
                });
            entry.lines = entry.lines.max(f.lines);
            entry.occurrences.push(Fragment {
                file: files[f.file].path.clone(),
                start_line: f.start,
                end_line: f.end,
                span: Some((f.token, f.tokens)),
            });
        }
        let mut out: Vec<Clone> = groups.into_values().collect();
        for c in &mut out {
            let head = c.occurrences.remove(0);
            c.occurrences.sort();
            c.occurrences.dedup();
            c.occurrences.insert(0, head);
        }
        out.sort_by(|a, b| {
            b.lines
                .cmp(&a.lines)
                .then_with(|| a.occurrences.cmp(&b.occurrences))
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(srcs: &[(&str, &str)], cfg: Config) -> Vec<Clone> {
        let mut interner = Interner::default();
        let norm = Normalizer { raw: false };
        let files: Vec<_> = srcs
            .iter()
            .map(|(p, s)| tokenize_file(PathBuf::from(p), s, norm, &mut interner))
            .collect();
        let mut d = Detector::new(cfg);
        for i in 0..files.len() {
            d.scan(&files, i);
        }
        d.finish(&files)
    }

    const BODY: &str = "
fn total(items: &[Item]) -> u64 {
    let mut sum = 0;
    for item in items {
        if item.active {
            sum += item.price * item.quantity;
        }
    }
    sum
}
";

    #[test]
    fn finds_a_renamed_copy_across_files() {
        let renamed = BODY
            .replace("total", "grand_total")
            .replace("sum", "acc")
            .replace("item", "row");
        let clones = run(
            &[("a.rs", BODY), ("b.rs", &renamed)],
            Config {
                min_tokens: 20,
                min_lines: 5,
            },
        );
        assert_eq!(clones.len(), 1);
        assert_eq!(clones[0].occurrences.len(), 2);
        assert_eq!(clones[0].occurrences[0].file, PathBuf::from("a.rs"));
        assert_eq!(clones[0].occurrences[0].start_line, 2);
    }

    #[test]
    fn primitive_types_stay_concrete() {
        let other = BODY.replace("u64", "f32");
        let clones = run(
            &[("a.rs", BODY), ("b.rs", &other)],
            Config {
                min_tokens: 50,
                min_lines: 5,
            },
        );
        assert!(clones.is_empty());
    }

    #[test]
    fn finds_a_copy_inside_one_file() {
        let src = format!("{BODY}\n{}", BODY.replace("total", "other"));
        let clones = run(
            &[("a.rs", &src)],
            Config {
                min_tokens: 20,
                min_lines: 5,
            },
        );
        assert_eq!(clones.len(), 1);
        assert_eq!(clones[0].occurrences[1].start_line, 13);
    }

    #[test]
    fn imports_are_masked_with_their_visibility_and_attributes() {
        let t = lexer::tokenize(
            "#[doc(hidden)]\npub use a::b;\npub(crate) use c::{d, e};\nfn f() { use g::h; x(); }",
        );
        let kept: Vec<&str> = t
            .iter()
            .zip(import_mask(&t))
            .filter(|(_, m)| !m)
            .map(|(t, _)| t.text.as_str())
            .collect();
        assert_eq!(kept, ["fn", "f", "(", ")", "{", "x", "(", ")", ";", "}"]);
    }

    #[test]
    fn short_code_is_not_reported() {
        let clones = run(
            &[("a.rs", BODY), ("b.rs", BODY)],
            Config {
                min_tokens: 100,
                min_lines: 5,
            },
        );
        assert!(clones.is_empty());
    }

    #[test]
    fn a_copy_pairs_with_its_closest_original() {
        // b.rs and c.rs share a long body; a.rs shares only its opening. The
        // copy in c.rs must be reported against b.rs, at full length.
        let head =
            "fn f(x: i32) -> i32 { let a = x + 1; let b = a * 2; let c = b - 3; let d = c / 4;";
        let tail = "let e = d % 5; let g = e + 6; let h = g * 7; let i = h - 8; i }";
        let other = "let e = d + 9; let g = e - 9; let h = g * 9; let i = h + 9; i }";
        let a = format!("{head}\n{other}\n");
        let full = format!("{head}\n{tail}\n").replace(' ', "\n");
        let found = run(
            &[("a.rs", &a), ("b.rs", &full), ("c.rs", &full)],
            Config {
                min_tokens: 30,
                min_lines: 1,
            },
        );
        let longest = found.iter().max_by_key(|c| c.tokens).unwrap();
        let files: Vec<_> = longest
            .occurrences
            .iter()
            .map(|o| o.file.to_str().unwrap())
            .collect();
        assert_eq!(files, ["b.rs", "c.rs"]);
        assert!(longest.tokens > 60);
    }
}
