# Edgewit — rules for every agent

This is the `factory` branch: a clean rebuild of Edgewit. Read `docs/spec.md` (what we build) and `docs/workflow.md` (how we build it, and your role's limits).

## Non-negotiable

- Never add jemalloc in any form (`tikv-jemallocator`, `jemallocator`, `tikv-jemalloc-sys`). Use the system allocator.
- `cargo clippy --all-targets --all-features -- -D warnings -W clippy::pedantic` must pass, tests included.
- No `.rs` file over 500 lines. One module per file. Unit tests go in a sibling `tests.rs`.
- `#![forbid(unsafe_code)]`.
- Never modify `.github/`, `.claude/`, `CODEOWNERS`, `deny.toml`, `CLAUDE.md` or `docs/workflow.md`.
- Never claim a step is done without CI evidence. If you cannot finish, stop with `status: blocked` and a reason from `docs/workflow.md`.

## Style

- Simplest solution that passes the acceptance tests. DRY. No speculative abstractions.
