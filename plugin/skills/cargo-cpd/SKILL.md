---
name: cargo-cpd
description: Find duplicated code, orphan .rs files and unrouted Laravel handlers (files no `mod` line declares, which Rust silently skips) in a Rust or Laravel for Rust project. Use before finishing a change that added or moved Rust files or copied code, when asked about duplication or dead files, or when a #[command], #[listener], #[job] or #[singleton] never seems to run.
license: MIT
---

# cargo-cpd

`cargo-cpd` finds three things in Rust code:

- **Clones**: the same code in two or more places, also when identifiers or
  literals were renamed.
- **Orphan files**: `.rs` files no `mod` line declares. Rust compiles only the
  modules a crate declares and skips any other file **without a warning**. In a
  Laravel for Rust app, every `#[command]`, `#[listener]`, `#[job]`,
  `#[singleton]`, `#[bind]`, `#[policy]` or `#[flag]` in such a file never
  registers, and nothing reports it.
- **Orphan handlers** (Laravel for Rust): public functions in
  `src/http/handlers` that no route uses.

## Run it

```sh
cargo cpd --format agent --changed    # findings your edits touch (use this before finishing a change)
cargo cpd --format agent              # the whole project
```

If the command is missing, install it with `cargo install cargo-cpd`.

The output is one finding per line, followed by a `SUMMARY` line:

```
CLONE kind=exact scope=src renamed=0.10 lines=18 tokens=142 at=src/http/handlers/posts.rs:40-57,src/http/handlers/pages.rs:22-39 action="..."
ORPHAN_FILE file=src/jobs/send_digest.rs reason="..." action="add `mod send_digest;` to src/jobs/mod.rs if the file is still needed, otherwise delete it"
ORPHAN_HANDLER handler=posts::archive at=src/http/handlers/posts.rs:31 reason="..." action="register a route for it if it is still needed, otherwise delete it"
SUMMARY clones=1 test_clones=0 boilerplate=4 orphan_files=1 orphan_handlers=1 suppressed=0 duplicated_percent=1.20 files=84 lines=6120 status=fail
```

Exit code: `0` nothing found, `1` findings, `2` error.

Useful options:

- `--min-lines N` / `--min-tokens N`: report smaller clones (defaults 5 and 100).
- `--no-orphans`: duplicates only.
- `--exclude PATH`: leave a path prefix out of duplicate detection (repeatable).
- `--raw`: match exact text instead of treating renamed copies as clones.
- `--changed=REF`: findings touching files changed since a branch or commit, e.g. `--changed=main`.
- `--format json`: full report with `schema_version`, for tools.

## Acting on findings

**ORPHAN_FILE.** Decide whether the file is still wanted:

1. Wanted: add the `mod` line in the file named in `action`. For a module
   tests need, use `pub mod`. In Laravel for Rust, declare new top-level modules
   in `src/lib.rs` and their files in the module's `mod.rs`.
2. Not wanted, for example an old copy left after a refactor: delete it. Check
   whether it duplicates live code first (it often appears in a CLONE line too).

Never leave an orphan file in place: it reads as working code and is not.

**ORPHAN_HANDLER.** A public handler that no `route.get(...)`, `resource!(...)`
or `use` refers to. Register its route if it is meant to be live, otherwise
delete it.

**CLONE.** Duplication is a smell, not always a bug. `kind=reordered` means mostly the
same statements, some edited or moved: often a stale copy. `scope=test` clones
matter less than `scope=src` ones. `renamed=` near 0 is a straight copy-paste;
a higher value means the copies have started to diverge, so check that a fix
made in one was made in the other:

1. Read every location listed in `at`.
2. If they must change together, extract the shared code into one function or
   module and call it from each place. In Laravel for Rust, keep handlers lean:
   move shared logic into a model method, a service registered with
   `#[singleton]`, or a shared module, rather than one handler calling another.
3. If they only look alike and will diverge (common for tests and seeders),
   leave them and say so.

Do not change behaviour while deduplicating, and run `cargo test` afterwards.

**Deliberate cases.** Mark them instead of leaving the finding: `// cpd:ignore <reason>`
before an item, `// cpd:ignore-start` / `// cpd:ignore-end` around a region,
`// cpd:keep <reason>` in an intentionally undeclared file or before a handler
that is routed later. Always give the reason. Suppressions are counted in the
summary.

Builder methods (`fn label(mut self, ..) -> Self`), `match` tables and import
lists are already set aside as boilerplate; do not "fix" them.

## Laravel for Rust preset

Picked automatically when `Cargo.toml` depends on `laravel-rust`:

- `database/migrations/` is left out of duplicate detection, because migrations
  are repetitive on purpose.
- Migration files loaded by `laravel::db::migrations!("database/migrations")`,
  and anything included by a macro path, count as declared, not orphans.
