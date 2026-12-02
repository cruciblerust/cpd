# Changelog

Every release, as it ships.

## v0.1.0 — 2026-12-02

- Added clone detection for Rust: Rabin-Karp exact and renamed copies, and edited or reordered function bodies (token bag), ported from phpcpd-next
- Added the Rust rules: builder runs and same-shape lists counted as boilerplate, `use` lists left out, test code labelled `scope=test`, `renamed=` consistency score on every exact clone
- Added orphan detection: `.rs` files no `mod` line declares, with the parent that should declare them
- Added the Laravel for Rust preset: unrouted handlers, `resource!` routes, `migrations!` and seeder paths, migrations left out of duplicate detection
- Added `--format agent`, `--format json`, `--changed[=REF]`, `cpd:ignore` / `cpd:keep` comments, and `cargo cpd skill --write` for `.agents`, `.claude` and `.opencode`
- Published on [crates.io](https://crates.io/crates/cargo-cpd): `cargo install cargo-cpd`
- Fixed the exact engine pairing a copy with the first place its opening matched, which could report a location that was not the same code; each copy is now paired with the place it matches longest
