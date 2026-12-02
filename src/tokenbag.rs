//! Reordered clone detection (Type-3): a port of phpcpd-next's TokenBag.
//!
//! Each function body becomes a *bag*: a multiset of its tokens with their order
//! thrown away. Two bodies whose bags overlap by at least `min_similarity` hold
//! the same material, even when statements were shuffled, which Rabin-Karp's
//! ordered windows cannot see.
//!
//! Tokens that occur in most bodies (`let`, `;`, `(`, `self`, ...) say nothing
//! about whether two bodies are related, so once there are enough bodies to
//! measure it, any token in more than 60% of them is a stopword: left out of the
//! similarity score and of the candidate index.

use std::collections::{HashMap, HashSet};

use crate::detect::{Clone, CloneKind, Fragment};
use crate::lexer::{Kind, Token};

use rayon::prelude::*;

const IDF_MIN_BLOCKS: usize = 5;
const IDF_STOP_THRESHOLD: f64 = 0.60;

#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub min_tokens: usize,
    pub min_similarity: f64,
}

struct Block {
    file: usize,
    start_line: u32,
    end_line: u32,
    bag: HashMap<u32, u32>,
    size: usize,
}

/// Function bodies with at least `min_tokens` tokens. A nested function or
/// closure belongs to the body it is written in.
fn blocks(
    file: usize,
    tokens: &[Token],
    intern: &mut HashMap<String, u32>,
    min_tokens: usize,
) -> Vec<Block> {
    #[derive(PartialEq)]
    enum State {
        Idle,
        Seeking,
        InBody,
    }
    let mut out = Vec::new();
    let mut state = State::Idle;
    let mut depth = 0usize;
    // Parentheses/brackets while seeking, so `-> [u8; 4]` doesn't end a signature.
    let mut nest = 0usize;
    let mut cur: Option<Block> = None;

    for (i, t) in tokens.iter().enumerate() {
        match state {
            State::Idle => {
                if t.text == "fn" && tokens.get(i + 1).is_some_and(|n| n.kind == Kind::Ident) {
                    state = State::Seeking;
                    nest = 0;
                }
            }
            State::Seeking => match t.text.as_str() {
                "(" | "[" => nest += 1,
                ")" | "]" => nest = nest.saturating_sub(1),
                ";" if nest == 0 => state = State::Idle, // trait method without a body
                "{" if nest == 0 => {
                    state = State::InBody;
                    depth = 1;
                    cur = Some(Block {
                        file,
                        start_line: t.line,
                        end_line: t.line,
                        bag: HashMap::new(),
                        size: 0,
                    });
                }
                _ => {}
            },
            State::InBody => {
                if t.text == "{" {
                    depth += 1;
                } else if t.text == "}" {
                    depth -= 1;
                    if depth == 0 {
                        let mut b = cur.take().unwrap();
                        b.end_line = t.line;
                        if b.size >= min_tokens {
                            out.push(b);
                        }
                        state = State::Idle;
                        continue;
                    }
                }
                let b = cur.as_mut().unwrap();
                let key = format!("{:?}:{}", t.kind, t.text);
                let next = intern.len() as u32;
                let id = *intern.entry(key).or_insert(next);
                *b.bag.entry(id).or_insert(0) += 1;
                if b.size == 0 {
                    b.start_line = t.line;
                }
                b.size += 1;
                b.end_line = t.line;
            }
        }
    }
    out
}

/// A bag as a sorted `(token, count)` list, so two bags intersect in one merge pass.
type Bag = Vec<(u32, u32)>;

fn overlap(a: &Bag, b: &Bag) -> usize {
    let (mut i, mut j, mut n) = (0, 0, 0usize);
    while i < a.len() && j < b.len() {
        match a[i].0.cmp(&b[j].0) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                n += a[i].1.min(b[j].1) as usize;
                i += 1;
                j += 1;
            }
        }
    }
    n
}

/// `files[i]` is (path, tokens), in the same sorted order as the exact pass.
pub fn detect(files: &[(&std::path::Path, &[Token])], cfg: Config) -> Vec<Clone> {
    let mut intern = HashMap::new();
    let blocks: Vec<Block> = files
        .iter()
        .enumerate()
        .flat_map(|(i, (_, toks))| blocks(i, toks, &mut intern, cfg.min_tokens))
        .collect();
    if blocks.is_empty() {
        return Vec::new();
    }

    let mut stop = HashSet::new();
    if blocks.len() >= IDF_MIN_BLOCKS {
        let mut df: HashMap<u32, usize> = HashMap::new();
        for b in &blocks {
            for k in b.bag.keys() {
                *df.entry(*k).or_insert(0) += 1;
            }
        }
        let n = blocks.len() as f64;
        stop.extend(
            df.into_iter()
                .filter(|&(_, f)| f as f64 / n > IDF_STOP_THRESHOLD)
                .map(|(k, _)| k),
        );
    }

    // Split every bag into the tokens that discriminate and the stopwords: the
    // first decides similarity, both together count the shared tokens.
    let split: Vec<(Bag, Bag)> = blocks
        .iter()
        .map(|b| {
            let mut useful: Bag = Vec::new();
            let mut common: Bag = Vec::new();
            for (&k, &n) in &b.bag {
                if stop.contains(&k) {
                    common.push((k, n))
                } else {
                    useful.push((k, n))
                }
            }
            useful.sort_unstable();
            common.sort_unstable();
            (useful, common)
        })
        .collect();
    let size: Vec<usize> = split
        .iter()
        .map(|(u, _)| u.iter().map(|&(_, n)| n as usize).sum())
        .collect();

    // Two bags can only reach `min_similarity` of the larger one if the smaller
    // is at least that fraction of its size. Sorted by size, each block need
    // only be compared with the few after it that are not too much larger.
    let mut order: Vec<usize> = (0..blocks.len()).filter(|&i| size[i] > 0).collect();
    order.sort_by_key(|&i| (size[i], i));

    let mut pairs: Vec<(usize, usize, usize)> = (0..order.len())
        .into_par_iter()
        .flat_map_iter(|p| {
            let i = order[p];
            let limit = size[i] as f64 / cfg.min_similarity;
            let (split, size, order) = (&split, &size, &order);
            order[p + 1..]
                .iter()
                .take_while(move |&&j| size[j] as f64 <= limit)
                .filter_map(move |&j| {
                    let max = size[i].max(size[j]);
                    let useful = overlap(&split[i].0, &split[j].0);
                    if (useful as f64) < cfg.min_similarity * max as f64 {
                        return None;
                    }
                    let shared = useful + overlap(&split[i].1, &split[j].1);
                    (shared >= cfg.min_tokens).then_some((i.min(j), i.max(j), shared))
                })
        })
        .collect();
    pairs.sort_unstable();

    pairs
        .into_iter()
        .map(|(i, j, shared)| {
            let (a, b) = (&blocks[i], &blocks[j]);
            Clone {
                kind: CloneKind::Reordered,
                test: false,
                divergence: None,
                lines: a.end_line + 1 - a.start_line,
                tokens: shared,
                occurrences: vec![
                    Fragment {
                        file: files[a.file].0.to_path_buf(),
                        start_line: a.start_line,
                        end_line: a.end_line,
                        span: None,
                    },
                    Fragment {
                        file: files[b.file].0.to_path_buf(),
                        start_line: b.start_line,
                        end_line: b.end_line,
                        span: None,
                    },
                ],
            }
        })
        .collect()
}

fn overlaps(a: &Fragment, b: &Fragment) -> bool {
    a.file == b.file && a.start_line <= b.end_line && b.start_line <= a.end_line
}

/// Merge the reordered pass into the exact one. A reordered pair is dropped when
/// an exact clone already connects the same two places: it is a coarser reading
/// of a finding that is already reported more precisely.
pub fn merge(mut exact: Vec<Clone>, reordered: Vec<Clone>) -> Vec<Clone> {
    let mut kept = Vec::new();
    for r in reordered {
        let (x, y) = (&r.occurrences[0], &r.occurrences[1]);
        let covered = exact.iter().any(|e| {
            e.occurrences.iter().any(|o| overlaps(o, x))
                && e.occurrences.iter().any(|o| overlaps(o, y))
        });
        if !covered && !overlaps(x, y) {
            kept.push(r);
        }
    }
    exact.extend(kept);
    exact.sort_by(|a, b| {
        b.lines
            .cmp(&a.lines)
            .then_with(|| a.occurrences.cmp(&b.occurrences))
    });
    exact
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::tokenize;
    use std::path::Path;

    #[test]
    fn finds_a_body_with_its_statements_shuffled() {
        let a = "fn setup(c: &mut Config) {
            c.name = load(\"name\"); c.port = parse(\"port\"); c.host = resolve(\"host\");
            c.retries = 3; c.timeout = secs(30); c.verbose = flag(\"verbose\");
        }";
        let b = "fn setup(c: &mut Config) {
            c.timeout = secs(30); c.verbose = flag(\"verbose\"); c.retries = 3;
            c.host = resolve(\"host\"); c.name = load(\"name\"); c.port = parse(\"port\");
        }";
        let (ta, tb) = (tokenize(a), tokenize(b));
        let files = [
            (Path::new("a.rs"), ta.as_slice()),
            (Path::new("b.rs"), tb.as_slice()),
        ];
        let found = detect(
            &files,
            Config {
                min_tokens: 30,
                min_similarity: 0.7,
            },
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, CloneKind::Reordered);
    }

    #[test]
    fn signatures_with_semicolons_still_find_the_body() {
        let src = "fn f() -> [u8; 4] { let a = [1, 2, 3, 4]; a }";
        let mut intern = HashMap::new();
        let b = blocks(0, &tokenize(src), &mut intern, 1);
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].size, 14);
    }
}
