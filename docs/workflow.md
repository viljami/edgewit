# Edgewit agent workflow ("the factory") — v0.2

Roles build on the [superpowers](https://github.com/obra/superpowers) skills, which are enabled for this project in `.claude/settings.json`. Superpowers supplies the *process*: brainstorm, plan, TDD, review, verify. This repo adds two things on top:

- **Role boundaries:** who may edit what. Enforced by a hook and by CI.
- **CI gates:** proof that does not rely on what an agent says about its own work.

## Principles

1. **Roles share artifacts, never context.** Each role runs as its own Claude Code session and sees only its inputs.
2. **Proof comes from CI.** A step is done when its gate is green.
3. **Restrictions are mechanical.** Rules live in `.github/roles.json`, one file read by both the per-agent hook and the CI check.
4. **Agents never edit the rules.** `.github/`, `.claude/`, `CLAUDE.md`, this file, `deny.toml`, `clippy.toml` and `rust-toolchain.toml` are human-owned.

## Pipeline

| # | Step | Role (`.claude/agents/`) | Superpowers skill | Input | Output | Gate (proof) |
|---|------|------|---|---|---|---|
| 1 | Shape | `product-owner` | `brainstorming` | Human, spec, OpenSearch docs | `tasks/T-NNN.toml` | **Ready**: every criterion has a runnable `check`; the human agreed |
| 2 | Split | `lead-dev` | `writing-plans` | Task, spec, architecture | Subtasks, ADRs | Each subtask passes Ready and fits its budget |
| 3 | Specify | `test-writer` (RED) | `test-driven-development`, `rust-testing` | Task only | Draft PR with failing tests | **roles** (test paths only); **red-gate** (tests fail before implementation); **oracle** (compat tests pass on real OpenSearch) |
| 4 | Build | `builder` | `test-driven-development` (GREEN), `verification-before-completion` | Task + PR branch | Implementation commits | **roles** (no test paths); **lint**, **deny**, **test** (amd64 + arm64), **image** (e2e on both architectures, size) |
| 5 | Attack | `red-team` | `systematic-debugging` | Task, diff, CI | Findings as proposed tests, each labeled `fix` or `harden`, and surviving mutants | `fix` → another round of steps 3–4 in the same PR; `harden` → step 6; out of scope → new task |
| 6 | Harden | `test-writer` (HARDEN) | `test-driven-development`, `rust-testing` | Task, diff, red-team report | Passing tests at the end of the PR (or a follow-up PR): unit tests per module, tests that kill surviving mutants | Must be green; no red gate |
| 7 | Review | `reviewer` | `requesting-code-review` | Task, diff, CI, red-team report | PR review comment with a verdict | Comment-only, for now |
| 8 | Merge | Human | `finishing-a-development-branch` | Approved PR | Squash-merge into `factory` | CODEOWNERS approval + all gates |

Each task runs on one branch and in one PR. The test writer opens the PR as a draft; the builder pushes to the same branch.

**Rounds.** A PR is a sequence of rounds: test-writer commits, then builder commits, repeated as needed. Round 1 implements the task. Each red-team `fix` finding starts a new round: the test writer adds failing tests, then the builder fixes the code. The builder can never touch test paths, so every round's tests are locked when it builds.

**Red gate, per round.** For each round, CI checks out the round's last test-writer commit: the new tests plus the code from before the round. It builds the image there and runs every test, e2e included, against it. At least one test must fail; otherwise that round's tests catch nothing.

**Red gate per test.** In each round, every test function added in the round must FAIL at the round's last test-writer commit. The full suite runs with `--no-fail-fast`, so one failing binary cannot hide a new test that passes. The result table is in the CI job summary. Round 1 often does not compile yet, because the API is new. That counts as red, but it cannot be verified per test; the oracle covers the compat tests.

**Harden.** Test-writer commits with no builder commit after them (at the end of a PR, or in a test-only PR) are hardening or refactoring. They have no red gate; they only have to be green.

Test conventions (rstest, insta snapshots, where an expected snapshot may come from) are in the project skill `.claude/skills/rust-testing/SKILL.md`. The test writer and the reviewer load it.

## Running a role

Each role is a separate, fresh session started from the repo root, so no context is shared:

```bash
claude --agent product-owner            # interactive: shape a new task with you
claude --agent lead-dev "Split tasks/T-007.toml"
claude --agent test-writer "RED for tasks/T-007.toml"
claude --agent builder "Build tasks/T-007.toml on PR #12"
claude --agent red-team "Attack PR #12"
claude --agent test-writer "RED round 2 on PR #12: red-team fix findings F1, F2"
claude --agent builder "Build round 2 on PR #12"
claude --agent test-writer "HARDEN PR #12: red-team harden findings"
claude --agent reviewer "Review PR #12"
```

Use a separate git worktree per task (`superpowers:using-git-worktrees`) when several tasks run at once. Later, a conductor script can chain these steps, and it will pass only artifacts between them.

## Follow-ups from review

The reviewer ends every review with a **Follow-ups** table: number, blocking or not, owner role, item, suggested home. The table is how review feedback becomes work:

| Item | What happens |
|---|---|
| Blocking, owner test writer or builder | A new round in the same PR |
| Blocking, owner lead dev or product owner | A docs or task commit in the same PR (their paths only) |
| Non-blocking | The product owner turns it into tasks: `claude --agent product-owner "Follow-ups from PR #N"` |

Task kinds decide the pipeline for a task:

| `kind` | Roles | Gates |
|---|---|---|
| `feature` | test writer (RED), then builder | red gate per round |
| `refactor` | builder only | structural `check`; existing tests stay green |
| `tests` | test writer only | green |
| `docs` | lead dev or product owner | green |

## Escape hatches (structured give-up)

Any role can stop by posting this on the PR, or telling the human in an interactive session:

```
status: blocked
reason: <spec-ambiguous | test-suspect | too-big | env-or-infra | budget-exhausted>
details: <what was tried, what is needed>
```

| Reason | Routed to |
|---|---|
| `spec-ambiguous` | Product owner, then the human |
| `test-suspect` | Test writer and product owner. **The builder never edits a test.** |
| `too-big` | Lead dev, to split the task |
| `env-or-infra` | Human |
| `budget-exhausted` | Human, with the attempt log |

**Superpowers overrides.** `subagent-driven-development` tells its orchestrator to make "rulings, not stalls" on ambiguity. Here, spec ambiguity is never ruled on by an agent: it goes back through the routes above.

## Enforcement layers

| Layer | What it stops | Where |
|---|---|---|
| Per-agent `PreToolUse` hook | Edits outside the role's paths; commits without an `Agent-Role` trailer; force pushes, merges, label changes, `git config`, `--no-verify` | `.claude/agents/*.md` → `.github/scripts/roles.py hook` |
| CI `roles` job | The same path rules for every commit in the PR, using the policy from the **base** branch, so a PR cannot loosen its own rules. Also: test-writer commits before builder commits | `.github/scripts/roles.py ci` |
| Hook + CI `roles`: `secret_paths` | Any role creating secret-looking files: `.env*`, keys, certificates, cloud credentials | `.github/roles.json` |
| CI `secrets` (gitleaks) | Secrets inside any file, in every pushed commit. Manual runs scan the full history | `ci.yml` |
| GitHub push protection | Known secret formats rejected at `git push`, before they reach GitHub | GitHub settings (below) |
| `.gitignore` | Accidental `git add` of local secret files | `.gitignore` |
| CI `roles`: `Cargo.toml` sections | Test writer changes only `[dev-dependencies]`; builder changes everything except `[dev-dependencies]`. Compared table by table on every commit | `.github/roles.json`, `roles.py` |
| Hook + CI: snapshots | `*.snap` and `snapshots/` are test paths (test writer only). Only the test writer may record or accept snapshots. CI runs `INSTA_UPDATE=no` and fails on committed pending snapshots | `roles.json`, `roles.py`, `lint.sh` |
| Hook: command auto-approval | Per-role `auto_allow_commands` (builder: docker, nc) run without a prompt. Each part of a compound command must match; anything else gets the normal prompt. Dangerous docker and nc flags are blocked for every role | `roles.json`, `roles.py` |
| CI `red-gate` | Per round: any **new test** that passes against the code from before the round (e2e included, against an image built at that commit; `--no-fail-fast`) | `ci.yml`, `roles.py`, `red_gate.py` |
| CI `oracle` | Compat tests that do not describe real OpenSearch | `ci.yml` |
| CI `changes` (path filter) | Wasted builds. Rust, lint, deny, oracle and image jobs run only when Rust, build or CI files change. Docs-only changes run only `secrets` and `roles`. When unsure, everything runs: CI files, manual runs and tags | `ci.yml` |
| CI `deny` | Shipped code: jemalloc, licenses, advisories. All code including tests: crates.io sources only. Dev-dependency advisories do not block, because tests are never released | `deny.toml`, `check-sources.sh` |
| CI `lint` | Clippy pedantic, fmt, 500-line limit, lint suppressions (flags passed explicitly, so `Cargo.toml` cannot weaken them) | `.github/scripts/lint.sh` |
| CI `image` size gate | More than 10 % growth without a maintainer's `size-increase-approved` label. The script checks that the label was applied by an admin or maintainer | `.github/scripts/size-gate.sh` |
| CODEOWNERS + branch protection | Merging without a human | GitHub settings (below) |

### Known gaps (to close as the factory matures)

- **Bash can write files.** The hook cannot see file writes made by shell commands. The CI `roles` job is the backstop.
- **Trailers are self-declared.** An agent commit without a trailer looks human to CI, and the hook blocks it at commit time, but CI cannot tell. Fix: give each role its own GitHub bot identity and check the commit author, not the trailer.
- **Compile errors count as red.** A test that only fails to compile also passes the red gate. The reviewer checks that the failure was for the right reason.
- **Round 1 e2e tests fail trivially**, because there is no server yet. They are proven against real OpenSearch by the oracle job instead. From round 2, the red gate runs them against a real image.
- **A later round can edit earlier tests.** The test writer may change any test in any round. The reviewer checks that a round only adds or tightens tests.
- **Shared lockfile.** A test writer's dev-dependency can move a shared crate's version in `Cargo.lock`. The reviewer checks that shipped crate versions did not change.
- **Workspace-inherited versions.** A dev-dependency declared `{ workspace = true }` gets its version from the root `Cargo.toml`, which the builder owns. Declare dev-dependency versions inline in the crate.
- **The hook allows partial edits.** It cannot see which `Cargo.toml` table an edit touches; CI does.

## GitHub settings (human, one time)

Apply these to both `factory` and `main`, under Settings → Rules → Rulesets:

- Require a pull request before merging, with **1 approval** and **review from Code Owners**. Dismiss stale approvals when new commits are pushed.
- Require **one** status check: `ci-ok`. It fails if any gate failed or was cancelled, and treats gates the path filter skipped as passed. Requiring the individual jobs does not work with path filtering: a skipped matrix job reports a different check name, so the requirement would wait forever.
- Block force pushes and deletions. Require linear history (squash merge).
- Create the label `size-increase-approved`.
- Settings → Advanced Security: turn on **Secret scanning** and **Push protection**.
- `ci-ok` covers `secrets` too, so docs-only PRs merge after the secret scan and role check, without a build.
- **If a secret is ever committed:** rotate it first. A pushed secret is compromised even after the history is rewritten. Only then remove it from history.
- Agent bot accounts, when added, get **Write** permission, never Maintain or Admin. That way they cannot approve size growth or change these settings.

## Rollout

0. **CI on `factory`, roles, CODEOWNERS.** ✅ This commit.
1. The human writes tasks; the test writer and builder agents run against locked tests.
2. Add the product owner interview with the Ready gate.
3. Add the lead dev for splitting, and ADRs.
4. Add the red team and HARDEN, with mutation testing.
5. Reviewer: comment-only. After it has agreed with the human on 20 PRs in a row, grant approval: give its bot account review rights and narrow CODEOWNERS to the human-only paths.
