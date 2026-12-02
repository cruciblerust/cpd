//! Token normalization: the Rust counterpart of phpcpd-next's `TokenNormalizer`.
//!
//! Folding identifiers to `ID` and literals to `NUM`/`STR` is what makes a
//! renamed copy (a Type-2 clone) match. Keywords, punctuation and the built-in
//! primitive types stay concrete: keeping `u8` apart from `String` is the
//! "type-anchored" precision rule, so same-shape code over different scalar
//! types is not reported as a clone.

use crate::lexer::{Kind, Token};

const PRIMITIVES: &[&str] = &[
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32",
    "f64", "bool", "char", "str",
];

#[derive(Debug, Clone, Copy)]
pub struct Normalizer {
    /// `--raw`: match exact text, no folding.
    pub raw: bool,
}

impl Normalizer {
    pub fn normalize<'a>(&self, t: &'a Token) -> &'a str {
        if self.raw {
            return &t.text;
        }
        match t.kind {
            Kind::Ident if PRIMITIVES.contains(&t.text.as_str()) => &t.text,
            Kind::Ident => "ID",
            Kind::Lifetime => "'LT",
            Kind::Str | Kind::Char => "STR",
            Kind::Num => "NUM",
            Kind::Keyword | Kind::Punct => &t.text,
        }
    }
}
