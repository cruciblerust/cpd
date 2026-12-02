//! Laravel for Rust: handlers no route uses.
//!
//! A public function in `src/http/handlers` exists to answer a route. If no route
//! points at it, it is dead, and the compiler cannot say so because it is `pub`.
//! A handler counts as routed when anything in the package refers to it:
//!
//! - by path: `posts::show` (in `route.get(...)`, `route!(...)`, a test, ...)
//! - through a resource: `resource!(posts)` routes `index`, `create`, `store`,
//!   `show`, `edit`, `update` and `destroy`; `resource!(posts::{index, show})`
//!   only those listed
//! - through a `use` that names it: `use crate::http::handlers::posts::{show}`

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::lexer::{Kind, Token};
use crate::suppress::Marks;

const RESOURCE_ACTIONS: &[&str] = &[
    "index", "create", "store", "show", "edit", "update", "destroy",
];

#[derive(Debug, Clone, Serialize)]
pub struct OrphanHandler {
    pub file: PathBuf,
    pub line: u32,
    /// `module::function`, as a route would name it.
    pub handler: String,
}

pub struct Source<'a> {
    pub path: &'a Path,
    pub tokens: &'a [Token],
    pub marks: &'a Marks,
}

fn module_of(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    if stem == "mod" {
        path.parent()
            .and_then(|p| p.file_name())
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    } else {
        stem.into_owned()
    }
}

/// `pub fn` / `pub async fn` at the top level of a file.
fn public_fns(tokens: &[Token]) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    for (i, t) in tokens.iter().enumerate() {
        match t.text.as_str() {
            "{" => depth += 1,
            "}" => depth = depth.saturating_sub(1),
            "pub" if depth == 0 => {
                // pub [(crate)] [async] [unsafe] fn name
                let mut j = i + 1;
                if tokens.get(j).is_some_and(|x| x.text == "(") {
                    while tokens.get(j).is_some_and(|x| x.text != ")") {
                        j += 1;
                    }
                    j += 1;
                }
                while tokens
                    .get(j)
                    .is_some_and(|x| matches!(x.text.as_str(), "async" | "unsafe" | "const"))
                {
                    j += 1;
                }
                if tokens.get(j).is_some_and(|x| x.text == "fn")
                    && let Some(name) = tokens.get(j + 1).filter(|x| x.kind == Kind::Ident)
                {
                    out.push((name.text.clone(), t.line));
                }
            }
            _ => {}
        }
    }
    out
}

/// Every `module::function` the package refers to.
fn references(sources: &[Source]) -> HashSet<String> {
    let mut refs = HashSet::new();
    for s in sources {
        let t = s.tokens;
        let mut i = 0;
        while i < t.len() {
            // a::b, including the tail of longer paths
            if t[i].kind == Kind::Ident
                && t.get(i + 1).is_some_and(|x| x.text == "::")
                && let Some(f) = t.get(i + 2).filter(|x| x.kind == Kind::Ident)
            {
                refs.insert(format!("{}::{}", t[i].text, f.text));
            }

            // resource!(path[::{a, b}])  and  use path::m::{a, b};
            let is_resource = t[i].text == "resource"
                && t.get(i + 1).is_some_and(|x| x.text == "!")
                && t.get(i + 2).is_some_and(|x| x.text == "(");
            let is_use = t[i].text == "use";
            if is_resource || is_use {
                let start = if is_resource { i + 3 } else { i + 1 };
                let mut module = String::new();
                let mut listed = Vec::new();
                let mut braces = 0;
                let mut j = start;
                while let Some(x) = t.get(j) {
                    match x.text.as_str() {
                        ";" => break,
                        ")" if is_resource && braces == 0 => break,
                        "{" => braces += 1,
                        "}" => braces -= 1,
                        _ if x.kind == Kind::Ident || x.text == "self" => {
                            if braces == 0 {
                                module = x.text.clone();
                            } else {
                                listed.push(x.text.clone());
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                if is_resource && listed.is_empty() {
                    for a in RESOURCE_ACTIONS {
                        refs.insert(format!("{module}::{a}"));
                    }
                }
                // Within braces, `posts::{show, store}` and nested `a::{b::{c}}`
                // both reduce to "the last module, then each name".
                for name in listed {
                    refs.insert(format!("{module}::{name}"));
                }
                i = j;
                continue;
            }
            i += 1;
        }
    }
    refs
}

/// `sources` are every reached file of one Laravel for Rust package.
pub fn find(pkg_dir: &Path, sources: &[Source]) -> Vec<OrphanHandler> {
    let handlers_dir = pkg_dir.join("src/http/handlers");
    let refs = references(sources);
    let mut out = Vec::new();
    for s in sources.iter().filter(|s| s.path.starts_with(&handlers_dir)) {
        if s.marks.keep_file {
            continue;
        }
        let module = module_of(s.path);
        for (name, line) in public_fns(s.tokens) {
            let handler = format!("{module}::{name}");
            if refs.contains(&handler) || s.marks.is_kept(line) {
                continue;
            }
            out.push(OrphanHandler {
                file: s.path.to_path_buf(),
                line,
                handler,
            });
        }
    }
    out.sort_by(|a, b| a.file.cmp(&b.file).then(a.line.cmp(&b.line)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::tokenize;
    use crate::suppress;

    #[test]
    fn routed_handlers_are_live_and_the_rest_are_reported() {
        let routes = "use crate::http::handlers::{welcome, posts, invoices};\n\
            pub fn routes(route: &mut Router) {\n\
              route.get(\"/\", welcome::show);\n\
              resource!(posts);\n\
              resource!(invoices::{index, show});\n\
            }";
        let posts = "pub async fn index() {}\npub async fn show() {}\npub async fn archive() {}\nfn helper() {}";
        let invoices = "pub async fn index() {}\npub async fn show() {}\npub async fn edit() {}";
        let welcome =
            "pub async fn show() {}\n// cpd:keep wired in the next release\npub async fn beta() {}";
        let root = Path::new("/app");
        let files = [
            ("/app/src/routes/web.rs", routes),
            ("/app/src/http/handlers/posts.rs", posts),
            ("/app/src/http/handlers/invoices/mod.rs", invoices),
            ("/app/src/http/handlers/welcome.rs", welcome),
        ];
        let toks: Vec<_> = files.iter().map(|(_, s)| tokenize(s)).collect();
        let marks: Vec<_> = files
            .iter()
            .zip(&toks)
            .map(|((_, s), t)| suppress::scan(s, t))
            .collect();
        let sources: Vec<_> = files
            .iter()
            .zip(&toks)
            .zip(&marks)
            .map(|(((p, _), t), m)| Source {
                path: Path::new(p),
                tokens: t,
                marks: m,
            })
            .collect();
        let found: Vec<_> = find(root, &sources)
            .into_iter()
            .map(|h| h.handler)
            .collect();
        assert_eq!(found, ["invoices::edit", "posts::archive"]);
    }
}
