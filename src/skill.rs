//! The agent skill, embedded so `cargo cpd skill` can install it into a project
//! for whichever agents the project uses.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub const SKILL_MD: &str = include_str!("../plugin/skills/cargo-cpd/SKILL.md");

/// Where each agent looks for project skills.
/// - `.agents/skills`: Laravel for Rust's own convention (its `AGENTS.md` loads
///   skills from here), also read by OpenCode.
/// - `.claude/skills`: Claude Code, also read by OpenCode.
/// - `.opencode/skills`: OpenCode's native location.
pub const TARGETS: &[(&str, &str)] = &[
    ("agents", ".agents/skills/cargo-cpd/SKILL.md"),
    ("claude", ".claude/skills/cargo-cpd/SKILL.md"),
    ("opencode", ".opencode/skills/cargo-cpd/SKILL.md"),
];

pub fn install(root: &Path, which: &[String]) -> Result<Vec<PathBuf>> {
    let mut written = Vec::new();
    for (name, rel) in TARGETS {
        if !which.is_empty() && !which.iter().any(|w| w == name || w == "all") {
            continue;
        }
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&path, SKILL_MD).with_context(|| format!("writing {}", path.display()))?;
        written.push(path);
    }
    Ok(written)
}

/// The line to add under a project's `## Skills` heading in `AGENTS.md`.
pub const AGENTS_MD_LINE: &str = "- `cargo-cpd` — Finding duplicated code and orphan `.rs` files that no `mod` line declares (run `cargo cpd --format agent` before finishing a change).";
