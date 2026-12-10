# Edgewit agent workflow ("the factory") — v0.3

Roles build on the [superpowers](https://github.com/obra/superpowers) skills, which are enabled for this project in `.claude/settings.json`. Superpowers supplies the *process*: brainstorm, plan, TDD, review, verify. This repo adds three things on top:

- **Role boundaries:** who may edit what. Enforced by a hook and by CI.
- **CI gates:** proof that does not rely on what an agent says about its own work.
- **The conductor:** one script that runs the whole cycle over a GitHub issue queue, in small PRs.

## Principles

1. **Small PRs, small blast radius.** A unit of work is a subtask the lead dev split, never a whole product-owner task. One behavior, a few files, one sitting to review.
2. **Roles share artifacts, never context.** Each role runs as its own Claude Code session and sees only its inputs. Under the conductor, every agent run is a fresh `claude -p` process with Claude Code's auto memory off. Before each run, the worktree is reset to its last commit (ignored files such as `target/` stay), so uncommitted leftovers never reach the next role.
3. **Proof comes from CI.** A step is done when its gate is green.
4. **Nothing gets lost.** Anything outside a PR's scope becomes an inbox issue, not a bigger PR.
5. **Restrictions are mechanical.** Path rules live in `.github/roles.json`, one file read by both the per-agent hook and the CI check.
6. **Agents never edit the rules.** `.github/`, `.claude/`, `CLAUDE.md`, this file, `deny.toml`, `clippy.toml` and `rust-toolchain.toml` are human-owned.
7. **Leave the code better than you found it.** The builder and the test writer clean up and refactor the code around their task: the files it changes, the code those files use, and the code that uses them. Such cleanups are in scope; unrelated ones are spin-offs.

## Pipeline

```
inbox issue ──► product owner (triage) ──► ready ─────────────────────────────┐
                        │                                                     ▼
                        └─► needs-split ──► lead dev (split) ──► ready ──► test writer ──► builder ──► CI ──► reviewer
                                                                              ▲                                 │
                                                       changes (max 2 rounds) └─────────────────────────────────┤
                                                                                                                ▼
                                                                              merge (conductor) ◄── verdict: merge
```

| # | Step | Role (`.claude/agents/`) | Superpowers skill | Input | Output | Gate (proof) |
|---|------|------|---|---|---|---|
| 1 | Triage | `product-owner` | `brainstorming` (interview only) | Inbox issues, spec, OpenSearch docs | Decisions; specs `tasks/T-<issue>.toml` | Every criterion has a runnable `check`; scope traces to the spec |
| 2 | Split | `lead-dev` | `writing-plans` | Task, spec, architecture | One issue + spec per subtask; ADRs | Each subtask is small (see `lead-dev.md`) |
| 3 | Specify | `test-writer` | `test-driven-development`, `rust-testing` | Task only | Failing tests | **roles** (test paths only); **red check** (conductor); **oracle** |
| 4 | Build | `builder` | `test-driven-development` (GREEN), `verification-before-completion` | Task + branch | Implementation commits | **roles** (no test paths); **lint**, **deny**, **test** (amd64 + arm64), **image** (e2e, size) |
| 5 | Review | `reviewer` | `requesting-code-review`, `systematic-debugging` | Task, diff, CI | Review comment; verdict | Comment-only; the conductor acts on the verdict |
| 6 | Merge | conductor | — | Approved, green PR | Squash-merge into `main` | `ci-ok` + CODEOWNERS (see below) |

The reviewer also does what the red team used to: it attacks the PR (durability, OpenSearch divergence, input edges, resource limits, `cargo mutants --in-diff`) and turns confirmed findings into change requests or inbox issues.

**Versions.** Every PR with builder commits bumps the workspace version in the root `Cargo.toml` once, semver style: major for breaking changes, minor for new compatible behavior, patch for fixes and refactors. While the version is a pre-release (`2.0.0-alpha.N`), only `N` goes up; leaving the pre-release is your call. The reviewer checks the class, and the conductor sends a PR without a bump back to the builder.

**Rounds.** A PR is a sequence of rounds. Round 1 implements the task. When the reviewer asks for changes, each request goes to one owner: a missing or wrong test to the test writer (then the builder makes it pass), a code-only change straight to the builder. After **two** change rounds the conductor stops and asks the human: "can not finish".

**Red check, before the builder.** Right after the test writer's first round, the conductor builds the image at the test writer's last commit (the new tests plus the code from before the task) and runs every test, e2e included, with `--no-fail-fast` (`.github/scripts/red_gate.py`). Every new test function must fail, except the tests of acceptance criteria the task marks `already_holds = true`: those pin behavior that exists already, so they must pass. A test belongs to a criterion by name (`ac17_` at the start or after `_`). Tests that do not compile count as red, but are not verified per test. If the check fails, the test writer gets the result table and one retry; if it still fails, the item goes to you (`test-suspect`). A test writer that finds a criterion's behavior already exists, while the task does not mark it `already_holds`, stops with `spec-ambiguous`: only the spec may exempt a test. The result table is posted on the PR. In later rounds the check runs too but only reports, because the reviewer may ask for gap tests that pass by design; the reviewer checks that bug tests failed. Tasks without a builder (`kind = "tests"`) have no red check; their tests only have to be green.

Test conventions (rstest, insta snapshots, where an expected snapshot may come from) are in the project skill `.claude/skills/rust-testing/SKILL.md`. The test writer and the reviewer load it.

Task kinds decide the steps:

| `kind` | Steps | Gates |
|---|---|---|
| `feature` | test writer, builder, reviewer | red check before the builder |
| `refactor` | builder, reviewer | structural `check`; existing tests stay green |
| `tests` | test writer, reviewer | green |
| `docs` | lead dev, reviewer | green |

## The queue: GitHub issues

Every piece of work is a GitHub issue. Its **state** is its label; its **spec** is `tasks/T-<issue>.toml` on `main` (field `issue = N` links the two; older tasks keep their ids, such as `T-003`).

| Label | Meaning | Set by |
|---|---|---|
| *(no state label)* | **Inbox**: new, unsorted | anyone; agents open these |
| `state:ready` | Spec on `main`, small, may be built | conductor, after triage or split |
| `state:needs-split` | Prioritized but too big | conductor, after triage or a `too-big` stop |
| `state:in-progress` | The conductor is on it | conductor |
| `state:needs-human` | Waiting for you. Answer in the issue, then **remove the label**: it goes back to triage | conductor |
| `state:epic` | Split into subtasks; closed automatically when they are all merged | conductor |
| `p0` / `p1` / `p2` | Priority: bugs and blockers first, then the current milestone, then improvements | conductor, from the product owner's decision |
| `high-risk` | Never auto-merged | you or the conductor (reviewer's call) |
| `po-clarified` | The product owner already tried to clarify it once; next time it goes to you | conductor |

**Only the conductor changes labels, closes issues and merges.** The hook blocks agents from doing any of it.

**A merged PR marks its issues done**, whoever merged it. After every merge into `main`, the `Issues on merge` workflow (`.github/workflows/issues-on-merge.yml`, running `conductor.py merged <PR>`) takes each issue the PR body closes (`Closes #N`, `Fixes #N`, `Resolves #N`), closes it, removes its `state:*` label, and closes its epic when that was the last open subtask. So a PR you merge by hand, such as a `high-risk` one or one over the size tripwire, ends the same way as one the conductor merged. Write `Closes #N` in your own PRs to get this.

Issues fit parallel work: each task runs on its own branch (`task/<id>`) in its own worktree, the claim is a label, and new spec files never collide because they are named after their issue number. Today the conductor runs one item at a time; running several conductors in parallel needs only an atomic claim (an assignee check), not a new design.

### Spin-off issues

Any role that notices something outside its task (a bug elsewhere, a refactor, a missing test, a wrong doc) files an inbox issue instead of widening its PR. Cleanups and refactors of the code around the task are not spin-offs: the builder and the test writer do them in the PR ("Improve the code around your task" in their agent files).

1. Search first: `gh issue list --state all --search "<keywords>"`. If it exists, add a comment there instead.
2. `gh issue create --title "<what is wrong, in one line>" --body "<where (file:line), evidence, why it matters>\n\nFiled-By: <role> (PR #N)"`. **No labels**: the product owner triages.
3. At most **3** new issues per run. Pick the ones that matter.

## The conductor

`.github/scripts/conductor.py` (human-owned) runs the cycle until the queue is empty, the budget is spent, or every remaining item needs you:

1. **Triage first.** If the inbox has issues, the product owner triages them all in one run (headless: it never waits for you). Its specs go to `main` in a small planning PR, which the conductor merges when CI is green. Triage runs before any build, so a small `p0` bug jumps the queue.
2. **Split next.** Before any build, the lead dev splits the highest-priority `needs-split` task, one per cycle, until none is left: whatever triage marked `needs-split`, and whatever an agent stopped as `too-big`. The lead dev opens one issue per subtask and writes their specs; the conductor marks them ready (with the parent's priority) and the parent `state:epic`. A task the lead dev finds small enough goes straight to ready.
3. **Build the next ready task**: highest priority, then lowest issue number, skipping tasks whose `depends_on` are not merged. Steps by `kind`; the conductor pushes, opens the PR (`Closes #N`), runs the red check between the test writer and the builder, waits for `ci-ok`, and gives red CI back to the last role (up to `max_builder_iterations` times).
4. **Review.** `merge`: the conductor merges if the PR is not `high-risk` and changes at most **300** non-test lines (tests, specs, docs and `Cargo.lock` do not count); otherwise it asks you. `changes`: a new round, at most two. `human`: it asks you.
5. **Stop** when there is nothing left to do, or before starting an item the budget may not cover. It then posts a digest in the "Conductor digest" issue and mentions you: what merged, what needs you, what it spent. That mention is your "what next?".

Stops by agents are routed, not dropped: `too-big` → lead dev; `spec-ambiguous` → back to triage once, then you; `test-suspect`, `env-or-infra`, `budget-exhausted` → you. One stuck item never stops the queue: the conductor moves on to the next one. An item interrupted by a usage limit stays `state:in-progress`; the next run resumes its PR at the review step.

```bash
make conductor-status                      # the queue and the next action; changes nothing
make conductor                             # run (defaults: 5 items, 50 USD)
python3 .github/scripts/conductor.py run --max-items 10 --max-usd 80
make conductor-test                        # unit tests of the conductor and the hook
```

**Following a run.** The conductor prints timestamped progress on stderr as it works, and the final digest on stdout:

```
17:20:01 queue: inbox 0, ready 3 (1 waiting on dependencies), needs-split 0, needs-human 0 | items 0/5, spent 0.00/50.00 USD
17:20:02 build #12 T-003 (feature): Return OpenSearch errors for unknown indices
17:20:02   round 1: test-writer
17:20:02   test-writer: started (transcript ../edgewit-conductor/logs/20261204-172002-test-writer.jsonl)
17:20:09     test-writer › Read: tasks/T-003.toml
17:24:40     test-writer › Bash: cargo test -p edgewit-e2e --test compat ac1_
17:31:15   test-writer: done in 11 min, 1.84 USD
17:31:16   PR opened: https://github.com/viljami/edgewit/pull/14
17:52:03   CI: still pending (20 min) https://github.com/…
17:58:40   review 1: merge
17:58:45   ✅ merged https://github.com/viljami/edgewit/pull/14 (T-003, 86 lines)
```

The same lines go to `../edgewit-conductor/logs/conductor.log`, so you can `tail -f` it from another terminal or after reconnecting. Each agent run's full event stream is in `logs/<time>-<role>.jsonl`, and its stderr is next to it.

**Stopping a run.** Press Ctrl-C (or send SIGTERM):

- **Once:** the conductor finishes the current item, including its review and merge, then stops and posts the digest. Agents, `git` and `gh` keep running through it.
- **Twice:** it stops now. It stops the agent and everything that agent started, puts the interrupted issue back to `state:ready` (the next run resumes its PR; unpushed commits are lost), and posts the digest. If a planning step was cut short, the digest says what to check: an open `plan/…` PR, or new unlabeled issues.
- **Three times:** it exits immediately, with no digest.

Do not `kill -9` the conductor: its agents keep running unattended. Use plain `kill`, which counts as one Ctrl-C.

| Setting (environment) | Default | |
|---|---|---|
| `CONDUCTOR_MAX_ITEMS`, `CONDUCTOR_MAX_USD` | 5, 50 | Run budget. The conductor stops between items, never in the middle of one on purpose |
| `CONDUCTOR_MAX_CHANGE_ROUNDS` | 2 | Review rounds before "can not finish" |
| `CONDUCTOR_MAX_DIFF_LINES` | 300 | Size tripwire for auto-merge |
| `CONDUCTOR_HOME` | `../edgewit-conductor` | Worktrees and agent transcripts (`logs/`) |
| `CONDUCTOR_LEAN_CTX` | `auto` | Compress agents' shell output with [lean-ctx](https://github.com/yvgude/lean-ctx): `auto` when it is on `PATH`, `on` to require it, `off` never. The first log line says which |
| `CONDUCTOR_CLAUDE_FLAGS` | `--permission-mode acceptEdits --allowedTools=Bash,WebFetch,WebSearch,Skill,Agent` | How headless agents run |

**Where to run it.** Headless agents cannot answer permission prompts, so they run with shell access; the role hook still blocks edits outside the role and the dangerous commands listed below. Run the conductor in a container, VM or devcontainer with a GitHub token for this repository only, not on a machine with other credentials. It needs `git`, `gh` (authenticated), `claude`, Rust, Docker and Python 3.11+, and preferably `lean-ctx` (`cargo install lean-ctx`).

**Token use.** Most of an agent's tokens are what its shell commands print: cargo builds and tests, clippy, CI logs, docker. With lean-ctx installed, every agent's Bash call goes through `.github/scripts/lean-ctx-hook.sh`, which hands it to `lean-ctx hook rewrite`: the command runs as `lean-ctx -c '<command>'`, with the same exit code, and the agent sees compressed output. lean-ctx does not rewrite a command that a deny or ask rule matches, and the role hook still checks the original command. The hook does nothing outside the conductor, so role sessions you start yourself are unchanged; run `lean-ctx init --agent claude` if you want it there too. `lean-ctx gain` shows what it saved.

### Conductor protocol

When the prompt starts with `[conductor]`, a role ends its final message with one fenced block that the conductor parses. Its body is a single JSON object, not YAML or `key: value` lines. Without it, the conductor treats the run as `blocked` (`env-or-infra`).

````
```conductor
{"status": "done"}
```
````

| Role | `status: done` adds |
|---|---|
| test writer, builder | nothing |
| reviewer | `"verdict": "merge" \| "changes" \| "human"`, `"high_risk": bool`, `"changes": [{"owner": "test-writer" \| "builder" \| "lead-dev", "item": "..."}]`, `"details"` |
| product owner (triage) | `"decisions": [{"issue": N, "action": "ready" \| "needs-split" \| "close" \| "needs-human", "priority": "p0" \| "p1" \| "p2", "note": "..."}]` |
| lead dev (split) | `"subtasks": [N, ...]` in build order; empty when already small |

To stop: `{"status": "blocked", "reason": "<reason>", "details": "<what was tried, what is needed>"}` with a reason from the table below.

## Running a role by hand

Each role still works as a separate, fresh session from the repo root:

```bash
claude --agent product-owner                       # interview: shape a new task with you
claude --agent lead-dev "Split tasks/T-001.toml"
claude --agent test-writer "RED for tasks/T-007.toml"
claude --agent builder "Build tasks/T-007.toml on PR #12"
claude --agent reviewer "Review PR #12"
```

## Escape hatches (structured give-up)

Any role can stop with `status: blocked` and one of these reasons:

| Reason | Routed to |
|---|---|
| `spec-ambiguous` | Product owner (back to triage), then the human |
| `test-suspect` | The human, with the evidence. **The builder never edits a test.** |
| `too-big` | Lead dev, to split the task |
| `env-or-infra` | Human |
| `budget-exhausted` | Human, with the attempt log |

**Superpowers overrides.** `subagent-driven-development` tells its orchestrator to make "rulings, not stalls" on ambiguity. Here, spec ambiguity is never ruled on by a builder or test writer: it goes back through the routes above. The product owner may decide in triage, within the spec.

## Enforcement layers

| Layer | What it stops | Where |
|---|---|---|
| Per-agent `PreToolUse` hook | Edits outside the role's paths; commits without an `Agent-Role` trailer; force pushes, merges, label and issue-state changes, labeled issues, GitHub API writes, `git config`, `--no-verify` | `.claude/agents/*.md` → `.github/scripts/roles.py hook` |
| CI `roles` job | The same path rules for every commit in the PR, using the policy from the **base** branch, so a PR cannot loosen its own rules | `.github/scripts/roles.py ci` |
| Hook + CI `roles`: `secret_paths` | Any role creating secret-looking files: `.env*`, keys, certificates, cloud credentials | `.github/roles.json` |
| CI `secrets` (gitleaks) | Secrets inside any file, in every pushed commit. Manual runs scan the full history | `ci.yml` |
| GitHub push protection | Known secret formats rejected at `git push`, before they reach GitHub | GitHub settings (below) |
| `.gitignore` | Accidental `git add` of local secret files | `.gitignore` |
| CI `roles`: `Cargo.toml` sections | Test writer changes only `[dev-dependencies]`; builder changes everything except `[dev-dependencies]`. Compared table by table on every commit | `.github/roles.json`, `roles.py` |
| Hook + CI `roles`: helper crates | Both roles may add crates under `crates/` (the workspace members are a glob). `crates/edgewit-testkit-*` are test paths: test writer only, manifest included. Helper crates may have `[dependencies]` of their own, other helper crates included. No crate outside the test paths may reach a test crate through `[dependencies]` or `[build-dependencies]`, directly or through another crate (checked on the PR's result for every author) | `.github/roles.json`, `roles.py` |
| Hook + CI: snapshots | `*.snap` and `snapshots/` are test paths (test writer only). Only the test writer may record or accept snapshots. CI runs `INSTA_UPDATE=no` and fails on committed pending snapshots | `roles.json`, `roles.py`, `lint.sh` |
| Hook: command auto-approval | Per-role `auto_allow_commands` (builder: docker, nc) run without a prompt. Each part of a compound command must match; anything else gets the normal prompt. Dangerous docker and nc flags are blocked for every role | `roles.json`, `roles.py` |
| Conductor red check | Round 1: any **new test** that passes against the code from before the task, or a test of an `already_holds` criterion that fails (e2e included, against an image built at that commit; `--no-fail-fast`) | `conductor.py`, `red_gate.py` |
| CI `oracle` | Compat tests that do not describe real OpenSearch | `ci.yml` |
| CI `changes` (path filter) | Wasted builds. Rust, lint, deny, oracle and image jobs run only when Rust, build or CI files change. Docs-only changes run only `secrets` and `roles`. When unsure, everything runs: CI files, manual runs and tags | `ci.yml` |
| CI `deny` | Shipped code: jemalloc, licenses, advisories. All code including tests: crates.io sources only. Dev-dependency advisories do not block, because tests are never released | `deny.toml`, `check-sources.sh` |
| CI `lint` | Clippy pedantic, fmt, 500-line limit, lint suppressions (flags passed explicitly, so `Cargo.toml` cannot weaken them) | `.github/scripts/lint.sh` |
| CI `image` size gate | More than 10 % growth without a maintainer's `size-increase-approved` label. The script checks that the label was applied by an admin or maintainer | `.github/scripts/size-gate.sh` |
| CODEOWNERS + branch protection | Merging without a human, for every PR that touches a human-owned path | `.github/CODEOWNERS`, GitHub settings (below) |
| Conductor merge rules | Auto-merging `high-risk` PRs, PRs over the size tripwire, or PRs without a reviewer `merge` verdict and green `ci-ok` | `.github/scripts/conductor.py` |


### Known gaps (to close as the factory matures)

- **One identity.** The conductor merges with your GitHub token, so its merges look like yours. Fix: a bot account with Write permission for the conductor.
- **Headless shell access.** The hook is the only thing between a headless agent and the shell. Run the conductor in a sandbox (see "Where to run it").
- **Bash can write files.** The hook cannot see file writes made by shell commands. The CI `roles` job is the backstop.
- **Trailers are self-declared.** An agent commit without a trailer looks human to CI, and the hook blocks it at commit time, but CI cannot tell. Fix: give each role its own GitHub bot identity and check the commit author, not the trailer.
- **Compile errors count as red.** A test that only fails to compile also passes the red check. The reviewer checks that the failure was for the right reason.
- **Round 1 e2e tests fail trivially** when there is no server yet. They are proven against real OpenSearch by the oracle job instead.
- **The red check runs on the conductor's machine, not in CI.** A branch built by hand has no red check; its reviewer runs the new tests against `main` (`git checkout <last test-writer commit>`, `make e2e test`).
- **Later rounds are not red-gated.** Bug and gap tests cannot be told apart, so the check only reports after round 1.
- **A later round can edit earlier tests.** The test writer may change any test in any round. The reviewer checks that a round only adds or tightens tests.
- **Shared lockfile.** A test writer's dev-dependency can move a shared crate's version in `Cargo.lock`. The reviewer checks that shipped crate versions did not change.
- **Workspace-inherited versions.** A dev-dependency declared `{ workspace = true }` gets its version from the root `Cargo.toml`, which the builder owns. Declare dev-dependency versions inline in the crate.
- **Helper crates' own dependencies count as shipped for `cargo deny`.** `deny.toml` lists excluded crates by name (only `edgewit-e2e` today), so an advisory in a dependency of an `edgewit-testkit-*` crate blocks like shipped code. Stricter than needed; widen if it gets in the way.
- **The hook allows partial edits.** It cannot see which `Cargo.toml` table an edit touches; CI does.

## GitHub settings (human, one time)

Apply these to `main`, under Settings → Rules → Rulesets:

- Require a pull request before merging, with **0 required approvals** and **review from Code Owners**. With `.github/CODEOWNERS`, a PR that only touches agent-built paths (`crates/`, `tasks/`, `Cargo.toml`, `Cargo.lock`, `docs/architecture.md`, `docs/adr/`) merges without you; any PR touching another path needs your approval. Dismiss stale approvals when new commits are pushed.
- Require **one** status check: `ci-ok`. It fails if any gate failed or was cancelled, and treats gates the path filter skipped as passed. Requiring the individual jobs does not work with path filtering: a skipped matrix job reports a different check name, so the requirement would wait forever.
- Block force pushes and deletions. Require linear history (squash merge).
- Labels and issues: run `python3 .github/scripts/conductor.py setup` once. It creates the state and priority labels and the "Conductor digest" issue, opens an issue for every existing task, and opens a PR that links each spec to its issue. Pass `--done T-002 ...` for tasks that are already merged. Also create the label `size-increase-approved`.
- Settings → Advanced Security: turn on **Secret scanning** and **Push protection**.
- `ci-ok` covers `secrets` too, so docs-only PRs merge after the secret scan and role check, without a build.
- **If a secret is ever committed:** rotate it first. A pushed secret is compromised even after the history is rewritten. Only then remove it from history.
- Agent bot accounts, when added, get **Write** permission, never Maintain or Admin. That way they cannot approve size growth or change these settings.

## Rollout

0. CI, roles, CODEOWNERS. ✅
1. Test writer and builder against locked tests. ✅ (T-002)
2. Product owner, lead dev, red team and reviewer by hand. ✅ (T-002; the red team is now part of the reviewer)
3. **The conductor** (this version): issue queue, triage without the human, small PRs, auto-merge of agent-built paths.
4. A bot identity for the conductor; then parallel conductors with an atomic claim.
5. Reviewer approval rights: once the reviewer's verdict has matched yours on 20 PRs in a row, narrow CODEOWNERS further.
