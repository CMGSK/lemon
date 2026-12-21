# 0001: Root package stays the binary, libraries go under `crates/`

Status: accepted, 2026-12-21

## Context

Lemon is one 91k-line crate. Any edit recompiles all of it: 3.3 s for a trivial change and 8.9 s for a change to a function body. Module boundaries are unenforced, which lets `api` reach the global runtime and lets `settings` import a UI component.

Several things expect the binary at the root:

- the bench scripts (`bench/*.sh`) locate the `lemon` test binary with `cargo test --bin lemon`
- `examples/window_bench` lives at the root
- `build.rs` and `migrations/` sit at the root
- CI and `.cargo/config.toml` assume a root package

## Decision

The root `Cargo.toml` is both the workspace and the `lemon` package. Library crates live in `crates/<name>`. The workspace declares shared dependency versions, lints and profiles.

Crates are extracted one milestone at a time, starting at the bottom of the graph. A crate is added only when it enforces a boundary or cuts rebuild time. [target.md](../target.md) holds the list and the reasons behind it.

## Consequences

- Bench scripts, CI, the window bench and the flake keep working unchanged.
- `migrations/` moves with `lemon-storage` in D6, together with `build.rs`'s rerun rule.
- A virtual manifest with the binary under `crates/lemon` would be more uniform. It would also churn every script for no gain, so it was rejected.
