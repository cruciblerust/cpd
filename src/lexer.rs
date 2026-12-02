//! A small, forgiving Rust lexer.
//!
//! Clone detection needs a token stream with line numbers, not a syntax tree,
//! and it must never refuse a file: a half-edited file or an unusual macro body
//! is still code that can be duplicated. So this lexer accepts anything,
//! drops whitespace and comments (doc comments included — they are prose, not
//! code), and classifies what is left just enough for normalization.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ident,
    Keyword,
    Lifetime,
    Str,
    Char,
    Num,
    Punct,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub kind: Kind,
    pub text: String,
    /// 1-based line the token starts on.
    pub line: u32,
}

const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while", "yield",
];

/// Longest operators first, so `..=` wins over `..` and `<<=` over `<<`.
const PUNCTS: &[&str] = &[
    "<<=", ">>=", "...", "..=", "::", "->", "=>", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=",
    "*=", "/=", "%=", "^=", "&=", "|=", "<<", ">>", "..",
];

pub fn is_keyword(s: &str) -> bool {
    KEYWORDS.contains(&s)
}

pub fn tokenize(src: &str) -> Vec<Token> {
    let chars: Vec<char> = src.chars().collect();
    let n = chars.len();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line: u32 = 1;

    // A shebang line is not code.
    if src.starts_with("#!") && !src.starts_with("#![") {
        while i < n && chars[i] != '\n' {
            i += 1;
        }
    }

    let at = |j: usize| -> char { if j < n { chars[j] } else { '\0' } };

    while i < n {
        let c = chars[i];

        if c == '\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            continue;
        }

        // Comments.
        if c == '/' && at(i + 1) == '/' {
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && at(i + 1) == '*' {
            let mut depth = 0usize;
            while i < n {
                if chars[i] == '/' && at(i + 1) == '*' {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && at(i + 1) == '/' {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    if chars[i] == '\n' {
                        line += 1;
                    }
                    i += 1;
                }
            }
            continue;
        }

        let start = i;
        let start_line = line;

        // Raw strings: r"..", r#".."#, br#".."#, cr#".."#.
        let raw_prefix = match (c, at(i + 1)) {
            ('r', '"') | ('r', '#') => Some(1),
            ('b', 'r') | ('c', 'r') if matches!(at(i + 2), '"' | '#') => Some(2),
            _ => None,
        };
        if let Some(p) = raw_prefix {
            let mut j = i + p;
            let mut hashes = 0;
            while at(j) == '#' {
                hashes += 1;
                j += 1;
            }
            if at(j) == '"' {
                j += 1;
                'scan: while j < n {
                    if chars[j] == '\n' {
                        line += 1;
                    }
                    if chars[j] == '"' {
                        let mut k = 0;
                        while k < hashes && at(j + 1 + k) == '#' {
                            k += 1;
                        }
                        if k == hashes {
                            j += 1 + hashes;
                            break 'scan;
                        }
                    }
                    j += 1;
                }
                out.push(tok(Kind::Str, &chars[start..j.min(n)], start_line));
                i = j;
                continue;
            }
            // `r#ident` — a raw identifier; fall through to identifiers below.
        }

        // Strings, byte strings, C strings.
        if c == '"' || ((c == 'b' || c == 'c') && at(i + 1) == '"') {
            let mut j = if c == '"' { i + 1 } else { i + 2 };
            while j < n && chars[j] != '"' {
                if chars[j] == '\\' {
                    if at(j + 1) == '\n' {
                        line += 1;
                    }
                    j += 2;
                    continue;
                }
                if chars[j] == '\n' {
                    line += 1;
                }
                j += 1;
            }
            j = (j + 1).min(n);
            out.push(tok(Kind::Str, &chars[start..j], start_line));
            i = j;
            continue;
        }

        // Chars, byte chars and lifetimes.
        if c == '\'' || (c == 'b' && at(i + 1) == '\'') {
            let q = if c == '\'' { i } else { i + 1 };
            let is_char = at(q + 1) == '\\' || (at(q + 2) == '\'' && at(q + 1) != '\'');
            if is_char || c == 'b' {
                let mut j = q + 1;
                while j < n && chars[j] != '\'' && chars[j] != '\n' {
                    if chars[j] == '\\' {
                        j += 1;
                    }
                    j += 1;
                }
                j = (j + 1).min(n);
                out.push(tok(Kind::Char, &chars[start..j], start_line));
                i = j;
                continue;
            }
            let mut j = q + 1;
            while j < n && is_ident_continue(chars[j]) {
                j += 1;
            }
            out.push(tok(Kind::Lifetime, &chars[start..j], start_line));
            i = j;
            continue;
        }

        // Identifiers and keywords (raw identifiers included).
        if is_ident_start(c) || (c == 'r' && at(i + 1) == '#' && is_ident_start(at(i + 2))) {
            let mut j = if c == 'r' && at(i + 1) == '#' {
                i + 2
            } else {
                i
            };
            while j < n && is_ident_continue(chars[j]) {
                j += 1;
            }
            let text: String = chars[start..j].iter().collect();
            let kind = if is_keyword(&text) {
                Kind::Keyword
            } else {
                Kind::Ident
            };
            out.push(Token {
                kind,
                text,
                line: start_line,
            });
            i = j;
            continue;
        }

        // Numbers: 42, 0xff_u8, 1.5e-3f64, 1_000.
        if c.is_ascii_digit() {
            let hex = c == '0' && matches!(at(i + 1), 'x' | 'X' | 'b' | 'B' | 'o' | 'O');
            let mut j = i;
            loop {
                while j < n && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                    j += 1;
                }
                if !hex && matches!(chars[j - 1], 'e' | 'E') && matches!(at(j), '+' | '-') {
                    j += 1;
                    continue;
                }
                if !hex && at(j) == '.' && at(j + 1).is_ascii_digit() {
                    j += 1;
                    continue;
                }
                break;
            }
            out.push(tok(Kind::Num, &chars[start..j], start_line));
            i = j;
            continue;
        }

        // Punctuation.
        let mut matched = false;
        for p in PUNCTS {
            let len = p.chars().count();
            if i + len <= n && chars[i..i + len].iter().copied().eq(p.chars()) {
                out.push(Token {
                    kind: Kind::Punct,
                    text: (*p).to_string(),
                    line: start_line,
                });
                i += len;
                matched = true;
                break;
            }
        }
        if !matched {
            out.push(tok(Kind::Punct, &chars[i..i + 1], start_line));
            i += 1;
        }
    }

    out
}

fn tok(kind: Kind, chars: &[char], line: u32) -> Token {
    Token {
        kind,
        text: chars.iter().collect(),
        line,
    }
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

fn is_ident_continue(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<(Kind, String)> {
        tokenize(src)
            .into_iter()
            .map(|t| (t.kind, t.text))
            .collect()
    }

    #[test]
    fn lifetimes_and_chars_are_told_apart() {
        let k = kinds("fn f<'a>(x: &'a str) -> char { 'x' } let c = '\\n'; b'z'");
        assert!(k.contains(&(Kind::Lifetime, "'a".into())));
        assert!(k.contains(&(Kind::Char, "'x'".into())));
        assert!(k.contains(&(Kind::Char, "'\\n'".into())));
        assert!(k.contains(&(Kind::Char, "b'z'".into())));
    }

    #[test]
    fn raw_strings_and_comments() {
        let t = tokenize("/* a /* nested */ b */ let s = r#\"has \"quote\"\n\"#; // tail\nx");
        assert_eq!(t[0].text, "let");
        assert_eq!(t[3].kind, Kind::Str);
        assert_eq!(t.last().unwrap().text, "x");
        assert_eq!(t.last().unwrap().line, 3);
    }

    #[test]
    fn numbers_and_ranges() {
        let k = kinds("0..10 1.5e-3 0xff_u8 1..=2");
        let texts: Vec<_> = k.iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!(
            texts,
            ["0", "..", "10", "1.5e-3", "0xff_u8", "1", "..=", "2"]
        );
    }
}
