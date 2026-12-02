//! What a Rust file looks like at the item level, for the Rust-specific rules
//! the clone report applies on top of the token engines.
//!
//! - **Short-method runs.** Laravel-style fluent APIs in Rust need one tiny
//!   method per option (`fn label(mut self, l: impl Into<String>) -> Self {
//!   self.label = Some(l.into()); self }`), so a run of builders or
//!   constructors reads as a long clone even though nobody would extract a
//!   function from it. A clone made only of short methods is boilerplate.
//! - **Test code.** `tests/`, `benches/`, `#[cfg(test)]` modules and `#[test]`
//!   / `#[laravel::test]` / `#[tokio::test]` functions. Repetition there is often
//!   deliberate, so test clones are labelled and listed after source clones.

use std::path::Path;

use crate::lexer::{Kind, Token};

/// A function body with at most this many tokens is a "short method".
pub const SHORT_BODY_TOKENS: usize = 40;

#[derive(Debug, Clone, Copy)]
pub struct FnSpan {
    pub header_line: u32,
    pub end_line: u32,
    pub body_tokens: usize,
}

#[derive(Debug, Default, Clone)]
pub struct Shape {
    pub fns: Vec<FnSpan>,
    pub tests: Vec<(u32, u32)>,
    pub test_file: bool,
}

impl Shape {
    pub fn is_test(&self, start: u32, end: u32) -> bool {
        self.test_file || self.tests.iter().any(|&(a, b)| a <= start && end <= b)
    }

    /// Every function that starts inside the span is short, and there are at
    /// least two of them.
    pub fn is_short_method_run(&self, start: u32, end: u32) -> bool {
        let inside: Vec<_> = self
            .fns
            .iter()
            .filter(|f| f.header_line >= start && f.header_line <= end)
            .collect();
        inside.len() >= 2 && inside.iter().all(|f| f.body_tokens <= SHORT_BODY_TOKENS)
    }
}

/// The token index of the `}` closing the block opened at `open`.
fn block_end(tokens: &[Token], open: usize) -> usize {
    let mut depth = 0usize;
    for (i, t) in tokens.iter().enumerate().skip(open) {
        match t.text.as_str() {
            "{" => depth += 1,
            "}" => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    tokens.len().saturating_sub(1)
}

/// The `{` that opens the body of the item starting at `from`, unless a `;`
/// ends it first. Parentheses and brackets are skipped, so `-> [u8; 4]` works.
fn body_open(tokens: &[Token], from: usize) -> Option<usize> {
    let mut nest = 0usize;
    for (i, t) in tokens.iter().enumerate().skip(from) {
        match t.text.as_str() {
            "(" | "[" => nest += 1,
            ")" | "]" => nest = nest.saturating_sub(1),
            ";" if nest == 0 => return None,
            "{" if nest == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

/// `#[name]`, `#[a::name]` or `#[name(...)]` ending at or before `at`, where
/// `name` is the last path segment.
fn attribute_named(tokens: &[Token], hash: usize) -> Option<&str> {
    if tokens.get(hash + 1)?.text != "[" {
        return None;
    }
    let mut j = hash + 2;
    let mut last = None;
    while let Some(t) = tokens.get(j) {
        match t.text.as_str() {
            "]" | "(" => break,
            _ if t.kind == Kind::Ident || t.kind == Kind::Keyword => last = Some(t.text.as_str()),
            _ => {}
        }
        j += 1;
    }
    last
}

pub fn scan(path: &Path, tokens: &[Token]) -> Shape {
    let test_file = path.components().any(|c| {
        let c = c.as_os_str();
        c == "tests" || c == "benches"
    });
    let mut shape = Shape {
        test_file,
        ..Default::default()
    };

    for (i, t) in tokens.iter().enumerate() {
        if t.text == "fn" && tokens.get(i + 1).is_some_and(|n| n.kind == Kind::Ident) {
            if let Some(open) = body_open(tokens, i + 2) {
                let close = block_end(tokens, open);
                shape.fns.push(FnSpan {
                    header_line: t.line,
                    end_line: tokens[close].line,
                    body_tokens: close - open - 1,
                });
            }
        }
        if t.text == "#" {
            let attr = attribute_named(tokens, i);
            // #[test], #[laravel::test], #[tokio::test]: the function is a test.
            // #[cfg(test)]: the item (usually `mod tests { ... }`) is a test.
            let is_cfg_test = attr == Some("cfg")
                && tokens.get(i + 3).is_some_and(|x| x.text == "(")
                && tokens.get(i + 4).is_some_and(|x| x.text == "test");
            if attr == Some("test") || is_cfg_test {
                if let Some(open) = body_open(tokens, i + 1) {
                    shape
                        .tests
                        .push((t.line, tokens[block_end(tokens, open)].line));
                }
            }
        }
    }
    shape
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::tokenize;

    #[test]
    fn builder_runs_and_tests() {
        let src = "impl Field {
    pub fn label(mut self, l: impl Into<String>) -> Self {
        self.label = Some(l.into());
        self
    }
    pub fn hint(mut self, h: impl Into<String>) -> Self {
        self.hint = Some(h.into());
        self
    }
}
#[cfg(test)]
mod tests {
    #[laravel::test]
    async fn it_works(app: TestApp) { app.get(\"/\").await.assert_ok(); }
}
";
        let s = scan(Path::new("src/field.rs"), &tokenize(src));
        assert_eq!(s.fns.len(), 3);
        assert!(s.is_short_method_run(1, 10));
        assert!(!s.is_short_method_run(1, 4));
        assert!(s.is_test(13, 14));
        assert!(!s.is_test(2, 5));
        assert!(scan(Path::new("tests/api.rs"), &[]).is_test(1, 1));
    }
}

/// The longest repeating unit, in tokens, that still counts as a list.
pub const MAX_PERIOD: usize = 40;

/// Is this normalized token sequence a list of same-shaped entries: `match`
/// arms, an `else if` chain, a struct literal, a run of `quote!` lines? Such a
/// sequence matches any other list of the same shape, which is a property of
/// the syntax, not a copy. True when some period `p <= MAX_PERIOD` repeats at
/// least three times and `ids[i] == ids[i + p]` holds for 75% of positions.
pub fn is_periodic(ids: &[u32]) -> bool {
    let n = ids.len();
    (1..=MAX_PERIOD.min(n / 3)).any(|p| {
        let same = (0..n - p).filter(|&i| ids[i] == ids[i + p]).count();
        same * 100 >= (n - p) * 75
    })
}

/// How much two spans share their *names*: the distinct identifiers and
/// literals they have in common, over the larger set. Distinct, so a name
/// repeated on every line of a list (`quote`, `field_name`) counts once. A
/// list repeated with the same entries (`id: self.id, label: self.label, ...`
/// in two types) scores high; two lists that only share a shape (`"date" =>
/// Column::date(..)` against `"email" => Field::email(..)`) score low.
pub fn name_similarity(a: &[&Token], b: &[&Token]) -> f64 {
    fn names<'t>(ts: &[&'t Token]) -> std::collections::HashSet<&'t str> {
        ts.iter()
            .filter(|t| matches!(t.kind, Kind::Ident | Kind::Str | Kind::Num | Kind::Char))
            .map(|t| t.text.as_str())
            .collect()
    }
    let (x, y) = (names(a), names(b));
    let larger = x.len().max(y.len());
    if larger == 0 {
        return 1.0;
    }
    x.intersection(&y).count() as f64 / larger as f64
}

#[cfg(test)]
mod periodic_tests {
    use super::is_periodic;

    #[test]
    fn lists_are_periodic_and_code_is_not() {
        let arm = [1, 2, 3, 4, 5, 6, 7];
        let table: Vec<u32> = arm.iter().copied().cycle().take(7 * 8).collect();
        assert!(is_periodic(&table));
        let code: Vec<u32> = (0..60).map(|i| (i * 7919 % 31) as u32).collect();
        assert!(!is_periodic(&code));
    }
}

/// How far two equally long token spans are from a *consistent renaming*,
/// as the fraction of identifier positions where the name on one side does not
/// stand for one name on the other (jscpd's rule; cargo-dupes' positional
/// placeholders). `x = x + x` against `d = a + b` scores 0.5; a clean rename
/// scores 0. `None` when the spans are not aligned.
pub fn divergence(a: &[&Token], b: &[&Token]) -> Option<f64> {
    use std::collections::HashMap;
    if a.len() != b.len() {
        return None;
    }
    let mut ab: HashMap<&str, &str> = HashMap::new();
    let mut ba: HashMap<&str, &str> = HashMap::new();
    let (mut names, mut broken) = (0usize, 0usize);
    for (x, y) in a.iter().zip(b) {
        if x.kind != Kind::Ident || y.kind != Kind::Ident {
            continue;
        }
        names += 1;
        let fwd = *ab.entry(&x.text).or_insert(&y.text) == y.text;
        let back = *ba.entry(&y.text).or_insert(&x.text) == x.text;
        if !(fwd && back) {
            broken += 1;
        }
    }
    Some(if names == 0 {
        0.0
    } else {
        broken as f64 / names as f64
    })
}

#[cfg(test)]
mod divergence_tests {
    use super::divergence;
    use crate::lexer::tokenize;

    #[test]
    fn renaming() {
        let d = |a: &str, b: &str| {
            let (x, y) = (tokenize(a), tokenize(b));
            let (x, y): (Vec<_>, Vec<_>) = (x.iter().collect(), y.iter().collect());
            divergence(&x, &y).unwrap()
        };
        assert_eq!(d("let y = x + x;", "let b = a + a;"), 0.0);
        assert!(d("let y = x + x;", "let d = a + b;") > 0.0);
        assert_eq!(d("f(a, b)", "f(a, b)"), 0.0);
    }
}

#[cfg(test)]
mod name_tests {
    use super::name_similarity;
    use crate::lexer::tokenize;

    #[test]
    fn shared_vocabulary_does_not_make_two_tables_alike() {
        let sim = |a: &str, b: &str| {
            let (x, y) = (tokenize(a), tokenize(b));
            let (x, y): (Vec<_>, Vec<_>) = (x.iter().collect(), y.iter().collect());
            name_similarity(&x, &y)
        };
        let columns = r#""date" => quote! { Column::date(#f) }, "tags" => quote! { Column::tags(#f) }, "json" => quote! { Column::json(#f) },"#;
        let fields = r#""email" => quote! { Field::email(#f) }, "url" => quote! { Field::url(#f) }, "radio" => quote! { Field::radio(#f) },"#;
        assert!(sim(columns, fields) < 0.5);
        let a = "Stat { id: self.id, label: self.label, hint: self.hint }";
        let b = "Chart { id: self.id, label: self.label, hint: self.hint }";
        assert!(sim(a, b) >= 0.5);
    }
}
