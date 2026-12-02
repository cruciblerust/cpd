//! Suppression comments, for duplication or orphans that are deliberate.
//!
//! ```text
//! // cpd:ignore-file                       the whole file, for clones
//! // cpd:ignore-start ... // cpd:ignore-end   a region
//! // cpd:ignore <reason>                   the item that follows (to the end of its `{}` block or `;`)
//! // cpd:keep <reason>                     an orphan file, or the handler that follows, is deliberate
//! ```
//!
//! A suppressed finding is not dropped silently: the report counts it, so a
//! growing pile of suppressions stays visible.

use crate::lexer::Token;

#[derive(Debug, Default, Clone)]
pub struct Marks {
    /// Inclusive line ranges where clones are suppressed.
    pub ignored: Vec<(u32, u32)>,
    /// The file carries `cpd:keep` outside any item, so it is deliberately undeclared.
    pub keep_file: bool,
    /// Lines of items marked `cpd:keep`.
    pub keep_items: Vec<(u32, u32)>,
}

impl Marks {
    pub fn is_ignored(&self, start: u32, end: u32) -> bool {
        self.ignored.iter().any(|&(a, b)| start <= b && a <= end)
    }

    pub fn is_kept(&self, line: u32) -> bool {
        self.keep_items.iter().any(|&(a, b)| a <= line && line <= b)
    }
}

/// The marker on a line, if it sits in a `//` comment.
fn marker(line: &str) -> Option<&str> {
    let c = line.find("//")?;
    let rest = line[c + 2..].trim_start_matches(['/', '!']).trim_start();
    let m = rest.strip_prefix("cpd:")?;
    Some(m.split_whitespace().next().unwrap_or(""))
}

/// The extent of the item starting at the first token after `line`.
fn item_after(tokens: &[Token], line: u32) -> Option<(u32, u32)> {
    let first = tokens.iter().position(|t| t.line > line)?;
    let start = tokens[first].line;
    let mut depth = 0usize;
    for t in &tokens[first..] {
        match t.text.as_str() {
            "{" => depth += 1,
            "}" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some((start, t.line));
                }
            }
            ";" if depth == 0 => return Some((start, t.line)),
            _ => {}
        }
    }
    Some((start, tokens.last()?.line))
}

pub fn scan(src: &str, tokens: &[Token]) -> Marks {
    if !src.contains("cpd:") {
        return Marks::default();
    }
    let mut m = Marks::default();
    let mut open: Option<u32> = None;
    for (i, text) in src.lines().enumerate() {
        let line = i as u32 + 1;
        match marker(text) {
            Some("ignore-file") => m.ignored.push((1, u32::MAX)),
            Some("ignore-start") => open = Some(line),
            Some("ignore-end") => {
                if let Some(s) = open.take() {
                    m.ignored.push((s, line));
                }
            }
            Some("ignore") => m.ignored.extend(item_after(tokens, line)),
            Some("keep") => match item_after(tokens, line) {
                // A `keep` before any code (or at the top of the file) keeps the file.
                Some(r) if tokens.first().is_some_and(|t| t.line < line) => m.keep_items.push(r),
                _ => m.keep_file = true,
            },
            _ => {}
        }
    }
    if let Some(s) = open {
        m.ignored.push((s, u32::MAX));
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::tokenize;

    #[test]
    fn markers() {
        let src = "// cpd:keep stub for later\nfn a() {}\n// cpd:ignore generated\nfn b() {\n  x();\n}\n// cpd:ignore-start\nfn c() {}\n// cpd:ignore-end\n// cpd:keep\npub fn d() {}\n";
        let m = scan(src, &tokenize(src));
        assert!(m.keep_file);
        assert_eq!(m.ignored, [(4, 6), (7, 9)]);
        assert!(m.is_kept(11));
        assert!(!m.is_ignored(1, 2));
        assert!(m.is_ignored(5, 5));
    }
}
