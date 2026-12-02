use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};

use cargo_cpd::{Options, scan, skill};

/// Copy/paste and orphan-file detection for Rust, with a Laravel for Rust preset.
///
/// Exit codes: 0 nothing found, 1 findings, 2 error.
#[derive(Parser, Debug)]
#[command(name = "cargo cpd", bin_name = "cargo cpd", version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// Directory to scan.
    #[arg(default_value = ".")]
    path: PathBuf,

    /// Minimum clone size in lines.
    #[arg(long, default_value_t = 5)]
    min_lines: u32,

    /// Minimum clone size in tokens.
    #[arg(long, default_value_t = 100)]
    min_tokens: usize,

    /// Match exact text: do not treat renamed copies as clones.
    #[arg(long)]
    raw: bool,

    /// Only exact and renamed clones: skip reordered-clone (TokenBag) detection.
    #[arg(long)]
    no_reordered: bool,

    /// How much two function bodies must overlap to be a reordered clone (0-1).
    #[arg(long, default_value_t = 0.7)]
    min_similarity: f64,

    /// Also list clones made only of short methods (builders, accessors).
    #[arg(long)]
    show_boilerplate: bool,

    /// Only report findings that touch files changed since REF (default HEAD),
    /// including uncommitted and untracked files. Clones are still matched
    /// against the whole project.
    #[arg(long, value_name = "REF", num_args = 0..=1, default_missing_value = "HEAD")]
    changed: Option<String>,

    /// Skip the orphan checks (files and, for Laravel for Rust, handlers).
    #[arg(long)]
    no_orphans: bool,

    /// Path prefix (relative to PATH) to leave out of duplicate detection. Repeatable.
    #[arg(long, value_name = "PATH")]
    exclude: Vec<String>,

    /// Do not apply framework presets (e.g. Laravel for Rust's migration exclusion).
    #[arg(long)]
    no_preset: bool,

    /// Output format.
    #[arg(long, value_enum, default_value_t = Format::Text)]
    format: Format,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum Format {
    /// For people.
    Text,
    /// One finding per line with the action to take, for coding agents.
    Agent,
    /// Full report with a versioned schema, for tools.
    Json,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Print the agent skill, or install it into a project with --write.
    Skill {
        /// Write SKILL.md into the project's agent skill folders.
        #[arg(long)]
        write: bool,
        /// Which agents: agents (.agents/skills: Laravel for Rust, OpenCode),
        /// claude (.claude/skills), opencode (.opencode/skills), or all.
        #[arg(long, value_delimiter = ',', default_value = "all")]
        target: Vec<String>,
        /// Project directory.
        #[arg(default_value = ".")]
        path: PathBuf,
    },
}

fn main() -> ExitCode {
    // `cargo cpd ...` runs this binary as `cargo-cpd cpd ...`.
    let mut args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "cpd") {
        args.remove(1);
    }
    let cli = Cli::parse_from(args);

    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("cargo-cpd: error: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    if let Some(Command::Skill {
        write,
        target,
        path,
    }) = cli.command
    {
        if !write {
            print!("{}", skill::SKILL_MD);
            return Ok(ExitCode::SUCCESS);
        }
        for p in skill::install(&path, &target)? {
            println!("wrote {}", p.display());
        }
        println!(
            "\nIf the project has an AGENTS.md with a `## Skills` list, add:\n{}",
            skill::AGENTS_MD_LINE
        );
        return Ok(ExitCode::SUCCESS);
    }

    let opts = Options {
        min_lines: cli.min_lines,
        min_tokens: cli.min_tokens,
        raw: cli.raw,
        reordered: !cli.no_reordered,
        min_similarity: cli.min_similarity,
        orphans: !cli.no_orphans,
        exclude: cli.exclude,
        presets: !cli.no_preset,
        show_boilerplate: cli.show_boilerplate,
        changed: match &cli.changed {
            Some(base) => Some(changed_files(&cli.path, base)?),
            None => None,
        },
    };
    let report = scan(&cli.path, &opts)?;
    match cli.format {
        Format::Text => print!("{}", report.text()),
        Format::Agent => print!("{}", report.agent()),
        Format::Json => println!("{}", serde_json::to_string_pretty(&report)?),
    }
    Ok(if report.has_findings() {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

/// Files changed since `base` (committed or not) plus untracked files, as
/// absolute canonical paths.
fn changed_files(path: &std::path::Path, base: &str) -> anyhow::Result<Vec<PathBuf>> {
    use anyhow::{Context, bail};
    let git = |args: &[&str]| -> anyhow::Result<String> {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(path)
            .args(args)
            .output()
            .context("running git (needed for --changed)")?;
        if !out.status.success() {
            bail!(
                "git {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let top = PathBuf::from(git(&["rev-parse", "--show-toplevel"])?.trim());
    let mut files = Vec::new();
    for list in [
        git(&["diff", "--name-only", base, "--"])?,
        git(&["ls-files", "--others", "--exclude-standard"])?,
    ] {
        for line in list.lines().filter(|l| !l.is_empty()) {
            let p = top.join(line);
            files.push(std::fs::canonicalize(&p).unwrap_or(p));
        }
    }
    files.sort();
    files.dedup();
    Ok(files)
}
