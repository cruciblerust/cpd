<p align="center">
  <img src="assets/mascot.svg" alt="cargo-cpd mascot: Ferris with a loupe" width="220">
</p>

# cargo-cpd

[![crates.io](https://img.shields.io/crates/v/cargo-cpd.svg)](https://crates.io/crates/cargo-cpd)
[![downloads](https://img.shields.io/crates/d/cargo-cpd.svg)](https://crates.io/crates/cargo-cpd)
[![license: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![site](https://img.shields.io/badge/site-cruciblerust.github.io%2Fcpd-b8361f.svg)](https://cruciblerust.github.io/cpd/)

**Copy/paste and orphan detection for Rust, built for Laravel for Rust apps
and the agents that write them.**

From the author of [phpcpd-next](https://github.com/phpcpd-next/phpcpd): the
same engines (Rabin-Karp exact matching plus the reorder-tolerant token bag),
rebuilt in Rust for Rust code and re-tuned on Laravel for Rust codebases. The
[whitepaper](docs/paper/clone-and-orphan-detection-for-laravel-rust.pdf)
explains every rule and the measurements behind it. Website:
[cruciblerust.github.io/cpd](https://cruciblerust.github.io/cpd/).

```sh
cargo install cargo-cpd
cargo cpd
```

> **cargo-cpd has no sponsors yet.** It is written and maintained by one
> person, in spare time, and given away under MIT. If it finds a copy or an
> orphan file in your project, or your agents use it, please support it on
> [Open Collective](https://opencollective.com/crucible-free-software), [GitHub Sponsors](https://github.com/sponsors/lucianofedericopereira) or [Ko-fi](https://ko-fi.com/lucianofedericopereira).
> Even a single donation tells me the work is worth continuing.

## What it finds

- **Clones.** The same code in two or more places, including renamed copies
  (Type-1/2) and bodies whose statements were edited or moved (Type-3, `kind=reordered`).
  Each exact clone also reports how consistently its names were renamed
  (`renamed=0.12`).
- **Orphan files.** `.rs` files no `mod` line declares. Rust skips them **without
  a warning**, so in Laravel for Rust any `#[command]`, `#[listener]`, `#[job]`,
  `#[singleton]` or `#[policy]` in them never registers.
- **Orphan handlers** (Laravel for Rust). Public functions in
  `src/http/handlers` that no route, `resource!` or `use` refers to.

## Tuned for Rust, not PHP

Rust is about 30% denser in tokens than PHP, and its idioms produce false
positives a PHP tool never sees. cargo-cpd handles each one explicitly:

| Rust pattern | What cargo-cpd does |
|---|---|
| Builder runs (`fn label(mut self, ..) -> Self { ..; self }` × 20) | Counted as boilerplate, not listed |
| `match` tables, `else if` chains, `quote!` arms with the same shape but different entries | Counted as lists, not listed |
| `use` / `pub use` re-export lists | Left out of the scan |
| Tests (`tests/`, `#[cfg(test)]`, `#[test]`, `#[laravel::test]`) | Labelled `scope=test`, listed after source clones |
| A smaller clone inside a larger one | Reported once |
| `#[derive(..)]` | Never expanded, so never a clone |

`--show-boilerplate` lists what was set aside.

## Laravel for Rust preset

Turned on automatically when a package depends on `laravel-rust`:

- `database/migrations/` is left out of duplicate detection, because migrations
  are repetitive on purpose.
- Files loaded by `laravel::db::migrations!("database/migrations")`,
  `#[path = "../database/seeders/mod.rs"]` and `include!` count as declared.
- Handlers are checked against `route.get(.., posts::show)`, `resource!(posts)`
  (all seven actions) and `resource!(posts::{index, show})`.

Turn it off with `--no-preset`.

## Built for agents

```sh
cargo cpd --format agent              # whole project
cargo cpd --format agent --changed    # only what your edits touch
```

```
CLONE kind=exact scope=src renamed=0.12 lines=19 tokens=127 at=src/resource.rs:825-843,src/resource.rs:851-869 action="extract the shared code into one function or module and call it from every location"
ORPHAN_FILE file=src/listeners/send_welcome_email.rs reason="no mod line declares it; Rust skips it without a warning" action="add `mod send_welcome_email;` to src/listeners/mod.rs if the file is still needed, otherwise delete it"
ORPHAN_HANDLER handler=welcome::about at=src/http/handlers/welcome.rs:7 reason="no route, resource! or use refers to it" action="register a route for it if it is still needed, otherwise delete it"
SUMMARY clones=1 test_clones=0 boilerplate=7 orphan_files=1 orphan_handlers=1 suppressed=0 duplicated_percent=1.20 files=28 lines=300 status=fail
```

- One finding per line, each with the action to take, so it costs little context.
- `--changed[=REF]` reports only findings that touch files changed since `REF`
  (default `HEAD`, uncommitted and untracked files included), still matched
  against the whole project.
- `--format json` gives the full report, with `schema_version` for tools.
- Deterministic: the same files give a byte-identical report.
- Exit codes: `0` nothing found, `1` findings, `2` error.

### Install the skill

```sh
cargo cpd skill --write
```

| Folder | Read by |
|---|---|
| `.agents/skills/cargo-cpd/` | Laravel for Rust's `AGENTS.md` convention, OpenCode |
| `.claude/skills/cargo-cpd/` | Claude Code, OpenCode |
| `.opencode/skills/cargo-cpd/` | OpenCode |

Use `--target agents,claude` to choose folders. In a Laravel for Rust app, also
add the printed line to the `## Skills` list in `AGENTS.md`.

### Claude Code plugin

This repository is also a Claude Code plugin marketplace:

```
/plugin marketplace add cruciblerust/cpd
/plugin install cargo-cpd@cargo-cpd
```

## Suppressing deliberate findings

```rust
// cpd:ignore generated from the OpenAPI spec   ← the item that follows
// cpd:ignore-start  ...  // cpd:ignore-end     ← a region
// cpd:ignore-file                              ← the whole file
// cpd:keep scaffold for the billing module     ← an orphan file, or the handler that follows
```

Suppressed findings are counted in the summary, never silently dropped.

## Options

| Option | Default | |
|---|---|---|
| `--min-lines N` | 5 | Minimum clone size in lines |
| `--min-tokens N` | 100 | Minimum clone size in tokens |
| `--min-similarity X` | 0.7 | Overlap needed for a reordered clone |
| `--no-reordered` | off | Exact and renamed clones only |
| `--raw` | off | Match exact text; renamed copies are not clones |
| `--show-boilerplate` | off | Also list builder runs and same-shape lists |
| `--changed[=REF]` | off | Only findings touching files changed since `REF` |
| `--no-orphans` | off | Duplicates only |
| `--exclude PATH` | | Leave a path prefix out of duplicate detection (repeatable) |
| `--no-preset` | off | Don't apply framework presets |
| `--format text\|agent\|json` | `text` | Output format |

## Reproducing the paper

```sh
bash bench/collect-facts.sh   # fetch the pinned corpora, regenerate every number
bash docs/paper/build.sh      # build the PDF
```

## Roadmap

- MCP server, so an agent can ask mid-edit whether code it is about to write already exists
- Baseline file: fail CI on new findings only
- Gapped clones (phpcpd-next's unified engine)
- Unused `pub` items across a workspace
- SARIF output, `[package.metadata.cpd]` config

## Support this work

cargo-cpd, [phpcpd-next](https://github.com/phpcpd-next/phpcpd) and
[Crucible](https://www.cruciblephp.com) are built by one person, with **no
donors so far**. Donations pay for the time that goes into the research, the
corpora runs and the fixes, and they decide how much of that time there can be.

- **[Open Collective](https://opencollective.com/crucible-free-software)**: best for companies and teams (invoices, public budget)
- **[GitHub Sponsors](https://github.com/sponsors/lucianofedericopereira)**: monthly or one-off, from your GitHub account
- **[Ko-fi](https://ko-fi.com/lucianofedericopereira)**: a one-off coffee
- Star the repository, and tell a Laravel for Rust team about it

## License

MIT © [Luciano Federico Pereira](https://github.com/lucianofedericopereira).
The mascot is based on Ferris the crab, who is in the public domain.
