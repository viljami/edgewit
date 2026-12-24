# Edgewit — rules for every agent

Edgewit is being rebuilt from scratch on `main`. Read `docs/spec.md` (what we build) and `docs/workflow.md` (how we build it, and your role's limits).

## Non-negotiable

- Never add jemalloc in any form (`tikv-jemallocator`, `jemallocator`, `tikv-jemalloc-sys`), nor any other allocator that fixes the page size at build time (such as snmalloc). The global allocator is mimalloc (ADR 0029), which reads the page size at runtime, so one image runs on 4K, 16K (Raspberry Pi 5) and 64K-page kernels.
- OpenSearch is the source of truth for every endpoint we implement (see `docs/spec.md`).
- `make lint test` must pass: fmt, clippy pedantic (tests included), no lint suppressions, 500-line limit.
- No `.rs` file over 500 lines. One module per file. Unit tests go in a sibling `tests.rs`.
- `#![forbid(unsafe_code)]`.
- **Run mutants when you add, remove or edit a test**: `make mutants FILES="<the source files it covers>"`. A new test must catch the breaks it is for, and removing or editing a test must let no new one survive (`docs/workflow.md`, "Mutants").
- Stay inside your role's paths (`.github/roles.json`). Never modify human-owned files: `.github/`, `.claude/`, `CLAUDE.md`, `docs/workflow.md`, `deny.toml`, `clippy.toml`, `rust-toolchain.toml`.
- Every agent commit carries the trailer `Agent-Role: <role>`.
- **Never bump the version in a PR.** release-plz keeps one standing release PR (`chore: release vX.Y.Z`) that bumps the workspace version in the root `Cargo.toml` and `Cargo.lock` and writes `CHANGELOG.md`; merging it is the release. So open PRs never conflict on the version. Give the semver class with a `Semver: major|minor|patch` trailer in a commit, or a conventional commit title (`feat:` is minor, `fix!:` or any `type!:` is major); none means patch. Major breaks behavior, minor adds compatible behavior, patch is fixes, refactors, tests and docs. Where docs or the site name the version a change ships in, write `vNEXT`: the release PR replaces it with the released version. CI fails a PR that changes the version.
- **Never commit secrets**: tokens, passwords, private keys, certificates, `.env` files, cloud credentials, real connection strings. Secrets come from environment variables or files outside the repo at runtime (spec §6). Test and example values must be obviously fake (`test-token`, `changeme`). If you find a secret in the repo or in your diff, stop with `status: blocked` (`env-or-infra`) and tell the human; do not try to scrub history yourself.
- **Security bar by code kind.** Shipped code (`edgewit-core`, `edgewit` `[dependencies]`) must pass every security gate. Test code and dev-dependencies are never released, so known advisories in them do not block. They still must: contain no secrets, come only from crates.io, and never weaken a test to make it pass. A test helper crate (`crates/edgewit-testkit-*`) may have regular dependencies of its own, other test helpers included, because nothing ships it. A shipped crate may use a test helper only from `[dev-dependencies]`, never as a regular dependency, not even through another crate.
- **A PR merges as soon as CI is green**: every check green, `ci-ok` included, `high-risk` PRs too. No human approval is waited for (`docs/workflow.md`). **When `main` has moved since that CI run, start the quick check first** and merge right after it passes (`docs/workflow.md`, "Merging").
- **Small PRs.** Do only what your task says. Anything else you notice (a bug elsewhere, a refactor, a wrong doc) becomes an inbox issue ("Spin-off issues" in `docs/workflow.md`), never part of your PR. The one exception: the builder and the test writer are encouraged to clean up and refactor the code around their task ("Improve the code around your task" in their agent files).
- Never claim a step is done without CI evidence. If you cannot finish, stop with `status: blocked` and a reason from `docs/workflow.md`.

## Style

- Simplest solution that passes the acceptance tests. DRY. No speculative abstractions.
- Shared code goes into small, single-purpose crates (packages, libraries) instead of being copied. The builder and the test writer may create them under `crates/` (test-only helpers: `crates/edgewit-testkit-*`); see their agent files.
