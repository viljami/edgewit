# Edgewit — rules for every agent

This is the `factory` branch: a clean rebuild of Edgewit. Read `docs/spec.md` (what we build) and `docs/workflow.md` (how we build it, and your role's limits).

## Non-negotiable

- Never add jemalloc in any form (`tikv-jemallocator`, `jemallocator`, `tikv-jemalloc-sys`). Use the system allocator.
- OpenSearch is the source of truth for every endpoint we implement (see `docs/spec.md`).
- `make lint test` must pass: fmt, clippy pedantic (tests included), no lint suppressions, 500-line limit.
- No `.rs` file over 500 lines. One module per file. Unit tests go in a sibling `tests.rs`.
- `#![forbid(unsafe_code)]`.
- Stay inside your role's paths (`.github/roles.json`). Never modify human-owned files: `.github/`, `.claude/`, `CLAUDE.md`, `docs/workflow.md`, `deny.toml`, `clippy.toml`, `rust-toolchain.toml`.
- Every agent commit carries the trailer `Agent-Role: <role>`.
- Never claim a step is done without CI evidence. If you cannot finish, stop with `status: blocked` and a reason from `docs/workflow.md`.

## Style

- Simplest solution that passes the acceptance tests. DRY. No speculative abstractions.
