# Edgewit agent workflow ("the factory") — draft v0.1

Roles build on the [superpowers](https://github.com/obra/superpowers) skills rather than reinventing them.
Superpowers supplies the *process* (brainstorm → plan → TDD → review → verify). This repo adds a thin layer on top: **role boundaries** (who may edit what) and **CI gates** (proof that does not rely on any agent's own report).

## Principles

1. **Roles share artifacts, never context.** Each role starts fresh with only its inputs, listed below.
2. **Proof comes from CI, not from agents.** A step is done when CI says so.
3. **Restrictions are mechanical.** They are enforced by tool permissions, hooks, CODEOWNERS and CI, not only by prompts.
4. **Agents never edit the rules.** `.github/`, `.claude/`, `CODEOWNERS`, `deny.toml`, `docs/workflow.md` and `CLAUDE.md` are owned by humans.

## Pipeline

| # | Step | Role | Superpowers skill | Input artifacts | Output artifact | Gate (proof) |
|---|------|------|-------------------|-----------------|-----------------|--------------|
| 1 | Shape | Product owner | `brainstorming` | Human request, `docs/spec.md` | `tasks/T-NNN.toml` with runnable acceptance checks | **Ready gate**: every criterion has a `check` command; human signs off |
| 2 | Plan & split | Lead dev | `writing-plans` | Task file, spec, `docs/architecture.md` | Subtasks (each passes the Ready gate), ADR if needed | Each subtask: one acceptance cluster, ≤ ~8 files |
| 3 | Specify tests | Test writer | `test-driven-development` (RED only) | Task file only | PR commit touching `tests/` and `*/tests.rs` only | **Red gate**: new tests fail on the base branch; CI records a hash of the test files |
| 4 | Build | Builder | `test-driven-development` (GREEN/REFACTOR), `verification-before-completion` | Task file + locked tests | Commits touching non-test code only | **Green gate**: locked tests unchanged and passing; full suite, clippy pedantic and line limits pass |
| 5 | Attack | Red team | `systematic-debugging` (adversarial) | Task file + diff + CI evidence | Findings → new failing tests (via the test writer) or "no findings" | Mutation score ≥ threshold on changed code |
| 6 | Review | Reviewer | `requesting-code-review` | Task file + diff + CI evidence + red-team report | PR review: comment / approve / request a human | Comment-only until it has agreed with the human on 20 PRs in a row |
| 7 | Finish | Human (later: reviewer) | `finishing-a-development-branch` | Approved PR | Merge into `factory` | Branch protection |

Superpowers' `subagent-driven-development` already runs steps 4 and 6 as a fresh subagent per task, with a spec-compliance review followed by a code-quality review. We use it as the orchestrator and add steps 3 and 5 as separate roles.

## Escape hatches (structured give-up)

Any role can stop with `status: blocked` in its output artifact. Each reason has a fixed route:

| Reason | Routed to |
|---|---|
| `spec-ambiguous` | Product owner (then the human) |
| `test-suspect` (builder thinks a test is wrong) | Test writer + product owner. **The builder never edits the test.** |
| `too-big` | Lead dev, to split the task |
| `env-or-infra` | Human |
| `budget-exhausted` (iterations or tokens) | Human, with the attempt log attached |

## Enforcement (to build in Phase 0)

- One `.claude/agents/<role>.md` per role, with per-role `permissions.deny`. For example: builder `Edit(**/tests/**)`, `Edit(**/tests.rs)`; test writer may edit only test paths.
- A CI job that fails a builder commit touching test paths, and any agent commit touching human-owned paths.
- Separate GitHub bot identities per role, so CODEOWNERS and branch protection can tell them apart.

## Rollout

0. **CI on `factory`**: fmt, clippy pedantic, line limit, `cargo deny`, unit/integration tests, image build, e2e on native amd64 + arm64 runners.
1. The human writes tasks and tests; one builder agent works against locked tests.
2. Add the test writer role and the red gate.
3. Add the product owner interview and the Ready gate.
4. Add the red team and mutation testing.
5. Add the reviewer in comment-only mode, then give it approval rights once it has earned them.
