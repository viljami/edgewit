# Edgewit agent workflow ("the factory") — v0.4

Roles build on the [superpowers](https://github.com/obra/superpowers) skills, which are enabled for this project in `.claude/settings.json`. Superpowers supplies the *process*: brainstorm, plan, TDD, review, verify. This repo adds three things on top:

- **Role boundaries:** who may edit what. Enforced by a hook and by CI.
- **CI gates:** proof that does not rely on what an agent says about its own work.
- **The conductor:** `studio`, from [agent-studio](https://github.com/viljami/agent-studio), runs the whole cycle over a GitHub issue queue, in small PRs. Edgewit's own rules for each role stay in `.claude/agents/`; `studio` adds them to its roles (see "The conductor").

## Principles

1. **Small PRs, small blast radius.** A unit of work is one small task, split by the product owner when it is bigger. One behavior, a few files, one sitting to review.
2. **Roles share artifacts, never context.** Each role runs as its own Claude Code session and sees only its inputs. Under `studio`, every agent run is a fresh `claude -p` process with Claude Code's auto memory off. Before each run, the worktree is reset to its last commit (ignored files such as `target/` stay), so uncommitted leftovers never reach the next role.
3. **Proof comes from CI.** A step is done when its gate is green.
4. **Nothing gets lost.** Anything outside a PR's scope becomes an inbox issue, not a bigger PR.
5. **Restrictions are mechanical.** Path rules live in `.github/roles.json`, one file read by both the per-agent hook and the CI check.
6. **Agents never edit the rules.** `.github/`, `.claude/`, `.agent-studio/`, `CLAUDE.md`, this file, `deny.toml`, `clippy.toml` and `rust-toolchain.toml` are human-owned.
7. **Leave the code better than you found it.** The builder and the test writer clean up and refactor the code around their task: the files it changes, the code those files use, and the code that uses them. Such cleanups are in scope; unrelated ones are spin-offs.

## Pipeline

```
inbox issue ──► product owner (triage) ──► ready ─────────────────────────────┐
                        │                                                     ▼
                        └─► split ──► product owner (subtasks) ──► ready ──► test writer ──► builder ──► CI ──► reviewer
                                                                              ▲                                 │
                                                       changes (max 2 rounds) └─────────────────────────────────┤
                                                                                                                ▼
                                                                              merge (conductor) ◄── verdict: merge
```

| # | Step | Role (`.claude/agents/`) | Superpowers skill | Input | Output | Gate (proof) |
|---|------|------|---|---|---|---|
| 1 | Triage | `product-owner` | `brainstorming` (interview only) | Inbox issues, spec, OpenSearch docs | Decisions; specs `tasks/T-<issue>.toml` | Every criterion has a runnable `check`; scope traces to the spec |
| 2 | Split | `product-owner` (in triage) | `writing-plans` | Task, spec, architecture | One issue + spec per subtask | Each subtask is small |
| 3 | Specify | `test-writer` | `test-driven-development`, `rust-testing` | Task only | Failing tests | **roles** (test paths only); **red** (reviewer); **oracle** |
| 4 | Build | `builder` | `test-driven-development` (GREEN), `verification-before-completion` | Task + branch | Implementation commits | **roles** (no test paths); **lint**, **deny**, **test** (amd64 + arm64), **image** (e2e, size) |
| 5 | Review | `reviewer` | `requesting-code-review`, `systematic-debugging` | Task, diff, CI | Review comment; verdict | Comment-only; the conductor acts on the verdict |
| 6 | Merge | conductor, or the agent whose PR it is | — | Green PR | Merge into `main` | every check green, `ci-ok` included, and `quick-check` when `main` has moved, + CODEOWNERS (see below) |

The reviewer also does what the red team used to: it attacks the PR (durability, OpenSearch divergence, input edges, resource limits, mutants) and turns confirmed findings into change requests or inbox issues.

**Mutants.** [`cargo mutants`](https://mutants.rs) breaks the code in small ways and runs the tests; a break that no test notices is a missing or weak test. Install it with `cargo install cargo-mutants --locked`.

- **Whoever adds, removes or edits a test** runs `make mutants FILES="<the source files it covers>"`. A new test catches the breaks it is for. After a removal or an edit, no break that was caught before survives. `make mutants` alone breaks the code the branch changed.
- **Every night** `.github/workflows/mutants.yml` breaks the code merged in the last day, then 1/28 of all of it, runs the comparison with OpenSearch (`edgewit-e2e --test compat`) on the survivors for up to 50 minutes a job, and posts those that remain as a comment on the issue "Mutants that no test notices". Six jobs stop after about five hours, and each takes its mutants in random order, so a day with many changes is sampled, not covered. The run gates nothing: a survivor may also be a break that changes nothing a user could see.
- **Limits.** A mutant is tested with the tests of its own crate, and code of `edgewit` outside `src/cluster` without the cluster suite, which takes minutes for each mutant. So a survivor of `make mutants` can still be caught by another crate's tests, the cluster suite or the image tests, and one of the nightly run by all of these but the comparison with OpenSearch.

**Versions.** PRs never change the workspace version: when every PR bumped it, every open PR conflicted with every other one on the same line of `Cargo.toml` and `Cargo.lock`. [release-plz](https://release-plz.dev) does it instead (`release-plz.toml`, `.github/workflows/release.yml`):

- After every push to `main` it opens or updates one standing release PR, `chore: release vX.Y.Z`. That PR bumps the workspace version in `Cargo.toml` and `Cargo.lock`, adds the release to `CHANGELOG.md`, and replaces `vNEXT` in the docs, the site and the READMEs with `X.Y.Z` (`.github/scripts/replace_vnext.py`).
- The class is the highest one the commits since the last `v*` tag ask for, among the commits that touch a crate: a `Semver: major|minor|patch` commit trailer, or a conventional commit title (`feat:` is minor; `type!:` or a `BREAKING CHANGE:` footer is major). None means patch: major for breaking changes, minor for new compatible behavior, patch for fixes, refactors, tests and docs. Docs-only and site-only commits release nothing on their own.
- **Merging the release PR is the release, and it is your call.** That push to `main` tags `vX.Y.Z`, creates the GitHub release with the changelog, and starts a CI run on the tag, which publishes the image as `X.Y.Z`, `X.Y` and `latest` (the last two only while no newer release exists). No later merge cancels that run. `release-images.yml` checks twice an hour, runs its failed jobs again, up to 4 attempts, and then opens an issue. Every other push to `main` publishes only `main` and `sha-…`. Several merges between releases share one release, and the version is decided once, when you merge.
- To release a different version, edit `Cargo.toml` and `Cargo.lock` on the release PR's branch by hand, or close the PR; the next push to `main` opens it again. A pre-release (`X.Y.Z-alpha.N`) only raises `N`.
- A new crate under `crates/` needs a `[[package]]` entry with `version_group = "edgewit"` in `release-plz.toml`, or its commits do not count towards a release.

CI's `version` job fails any other PR that changes the version, the reviewer checks the class, and the conductor sends a PR with a bump back to the builder.

**Rounds.** A PR is a sequence of rounds. Round 1 implements the task. When the reviewer asks for changes, each request goes to one owner: a missing or wrong test to the test writer (then the builder makes it pass), a code-only change straight to the builder. After **two** change rounds the conductor stops and asks the human: "can not finish".

**Red, before the builder.** In round 1, every new test function must fail against the code from before the task, except the tests of acceptance criteria the task marks `already_holds = true`: those pin behavior that exists already, so they must pass. A test belongs to a criterion when the criterion's `check` selects it (a `cargo test` filter that is part of the test's path, as cargo matches it). Tests are organized by functionality, never by task: see "Organize tests by functionality" in the test writer's instructions. The test writer runs this check before finishing. `studio` has no automatic red check yet, so the reviewer verifies it: it runs the new tests at the test writer's last commit (`make e2e test` at that commit) and asks for changes when a new test passes there. A test writer that finds a criterion's behavior already exists, while the task does not mark it `already_holds`, stops with `spec-ambiguous`: only the spec may exempt a test. Tasks without a builder (`kind = "tests"`) have no red step; their tests only have to be green.

Test conventions (rstest, insta snapshots, where an expected snapshot may come from) are in the project skill `.claude/skills/rust-testing/SKILL.md`. The test writer and the reviewer load it.

Task kinds decide the steps:

| `kind` | Steps | Gates |
|---|---|---|
| `feature` | test writer, builder, reviewer | red before the builder (checked by the reviewer) |
| `refactor` | builder, reviewer | structural `check`; existing tests stay green |
| `tests` | test writer, reviewer | green |
| `docs` | builder, reviewer | green |

## The queue: GitHub issues

Every piece of work is a GitHub issue. Its **state** is its label; its **spec** is `tasks/T-<issue>.toml` on `main` (field `issue = N` links the two; older tasks keep their ids, such as `T-003`).

| Label | Meaning | Set by |
|---|---|---|
| *(no state label)* | **Inbox**: new, unsorted | anyone; agents open these |
| `state:ready` | Spec on `main`, small, may be built | conductor, after triage |
| `state:in-progress` | The conductor is on it | conductor |
| `state:needs-human` | Waiting for you. Answer in the issue, then **remove the label**: it goes back to triage | conductor |
| `state:epic` | Split into subtasks; closed automatically when they are all merged | conductor |
| `p0` / `p1` / `p2` | Priority: bugs and blockers first, then the current milestone, then improvements | conductor, from the product owner's decision |
| `high-risk` | Worth your look after it merges; it merges when green like any PR | you or the conductor (reviewer's call) |
| `po-clarified` | The product owner already tried to clarify it once; next time it goes to you | conductor |
| `objective` / `quick` | Work you filed with `studio objective` or `studio task` | `studio` |
| `studio-digest` / `studio-scrum` | The "Studio digest" and "Daily scrum" issues; never triaged | `studio setup` |

**A PR merges as soon as CI is green.** Every check green, `ci-ok` included, is enough: no approval and no reviewer verdict is waited for, `high-risk` PRs included. The gates in CI are the guard rails. The conductor merges, or the agent whose PR it is.

**Merging: a quick check on the newest `main`.** Two PRs that each passed alone can break `main` together. A full CI run after every move of `main` would cost about 25 minutes each time, so CI runs once per PR, and a check of about 2 minutes comes right before the merge:

1. Every check on the PR is green.
2. If `main` has moved since that CI run, start the quick check on the PR's branch: `gh api -X POST repos/viljami/edgewit/actions/workflows/quick-check.yml/dispatches -f ref=<branch>`. It merges the newest `main` into the PR in CI only, and builds and lints the whole workspace (`.github/workflows/quick-check.yml`). Its result is listed on the PR as `quick-check`.
3. When it passes, merge right away. When it fails, bring `main` into the branch (`git merge origin/main`, no force push), fix the clash, push, and wait for CI again.

- **No quick check needed**: a PR for which CI skipped the Rust jobs (docs, the site, the release PR), or a PR whose CI ran on the current `main`.
- **A branch from before `quick-check.yml`** cannot start it: bring `main` in and let CI run once more.
- **What it misses**: a clash that only a test notices. `main`'s own CI run finds that one. Whoever merged last fixes it, or reverts, before merging anything else.
- Leave GitHub's auto-merge off: it does not wait for the quick check. GitHub's merge queue exists only for repositories an organization owns.

**Only the conductor changes labels and closes issues.** The hook blocks agents from doing either.

**A merged PR marks its issues done**, whoever merged it. After every merge into `main`, the `Issues on merge` workflow (`.github/workflows/issues-on-merge.yml`, running `conductor.py merged <PR>`) takes each issue the PR body closes (`Closes #N`, `Fixes #N`, `Resolves #N`), closes it, removes its `state:*` label, and closes its epic when that was the last open subtask. So a PR merged by hand or by auto-merge ends the same way as one the conductor merged. Write `Closes #N` in your own PRs to get this.

Issues fit parallel work: each task runs on its own branch (`task/<id>`) in its own worktree, the claim is a label, and new spec files never collide because they are named after their issue number. Today the conductor runs one item at a time; running several conductors in parallel needs only an atomic claim (an assignee check), not a new design.

### Spin-off issues

Any role that notices something outside its task (a bug elsewhere, a refactor, a missing test, a wrong doc) files an inbox issue instead of widening its PR. Cleanups and refactors of the code around the task are not spin-offs: the builder and the test writer do them in the PR ("Improve the code around your task" in their agent files).

1. Search first: `gh issue list --state all --search "<keywords>"`. If it exists, add a comment there instead.
2. `gh issue create --title "<what is wrong, in one line>" --body "<where (file:line), evidence, why it matters>\n\nFiled-By: <role> (PR #N)"`. **No labels**: the product owner triages.
3. At most **3** new issues per run. Pick the ones that matter.

## The conductor

Edgewit is run by `studio`, the conductor in [viljami/agent-studio](https://github.com/viljami/agent-studio) (`runtime/README.md` there: install, commands, settings, logs, stopping). It runs on your machine against your edgewit clone, and needs `git`, `gh` (authenticated), `claude`, Rust, Docker and Python 3.11+.

```bash
make conductor-status          # studio status: the queue and the next action; changes nothing
make conductor                 # studio run (agent-studio's defaults: 5 items, 20 USD)
studio run --repo . --max-items 10 --max-usd 80
studio objective --repo .      # tell the Head of Staff what you want; it files the objective
studio task --repo . "Title" --priority p0
```

What it does, in edgewit's terms:

1. **Triage first.** The product owner triages every inbox issue in one headless run and writes the specs on `main` in a small planning PR, which the conductor merges when CI is green. A task too big for one small PR is split by the product owner in the same run: one issue and spec per subtask; the parent becomes `state:epic`.
2. **Build the next ready task**: highest priority, then lowest issue number, skipping tasks whose `depends_on` are not merged. Steps by `kind`. The conductor pushes, opens the PR (`Closes #N`), waits for every check, and gives red CI back to the last role.
3. **Review.** `merge`: the conductor merges once CI is green, `high-risk` included. There is no fixed size limit: a PR too big to review well gets `changes` or `human` from the reviewer. `changes`: a new round, at most two. `human`: it asks you.
4. **Stop** when the queue is empty, the budget is spent, or you press Ctrl-C (once: after the current item; twice: now). It posts a summary in the "Studio digest" issue and mentions you.

**Edgewit's role rules.** `studio` uses agent-studio's generic roles and adds, for each role, `.agent-studio/roles/<role>.md` as it is on `main`. Those files hold only what is specific to Edgewit (the OpenSearch oracle, paths, version bump, secrets, the reviewer's red check and attack); the generic process stays in agent-studio. How a run works (branches, who pushes, merges and changes labels, the final block) is agent-studio's conductor protocol (`runtime/protocol.md` there). `.claude/agents/*.md` are the full agents for running a role by hand with `claude --agent`, the role hook included; keep a rule in both places when you change it.

**Where to run it.** Headless agents run with shell access, and under `studio` the role hook does not run: the CI `roles` job is the gate for role paths. Use a GitHub token that reaches only the studio's repositories.

**The old conductor.** `.github/scripts/conductor.py` stays for now: the `Issues on merge` workflow uses its `merged` command, and it is a fallback. It will be removed once `studio` covers PRs merged by hand.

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
| `too-big` | Product owner (back to triage), to split the task |
| `env-or-infra` | Human |
| `budget-exhausted` | Human, with the attempt log |

**Superpowers overrides.** `subagent-driven-development` tells its orchestrator to make "rulings, not stalls" on ambiguity. Here, spec ambiguity is never ruled on by a builder or test writer: it goes back through the routes above. The product owner may decide in triage, within the spec.

## Enforcement layers

| Layer | What it stops | Where |
|---|---|---|
| Per-agent `PreToolUse` hook (by-hand runs with `claude --agent`) | Edits outside the role's paths; commits without an `Agent-Role` trailer; force pushes, merges, label and issue-state changes, labeled issues, GitHub API writes, `git config`, `--no-verify` | `.claude/agents/*.md` → `.github/scripts/roles.py hook` |
| CI `roles` job | The same path rules for every commit in the PR, using the policy from the **base** branch, so a PR cannot loosen its own rules | `.github/scripts/roles.py ci` |
| Hook + CI `roles`: `secret_paths` | Any role creating secret-looking files: `.env*`, keys, certificates, cloud credentials | `.github/roles.json` |
| CI `secrets` (gitleaks) | Secrets inside any file, in every commit of a PR. Runs on main and on release tags scan the full history | `ci.yml` |
| GitHub push protection | Known secret formats rejected at `git push`, before they reach GitHub | GitHub settings (below) |
| `.gitignore` | Accidental `git add` of local secret files | `.gitignore` |
| CI `roles`: `Cargo.toml` sections | Test writer changes only `[dev-dependencies]`; builder changes everything except `[dev-dependencies]`. Compared table by table on every commit | `.github/roles.json`, `roles.py` |
| Hook + CI `roles`: helper crates | Both roles may add crates under `crates/` (the workspace members are a glob). `crates/edgewit-testkit-*` are test paths: test writer only, manifest included. Helper crates may have `[dependencies]` of their own, other helper crates included. No crate outside the test paths may reach a test crate through `[dependencies]` or `[build-dependencies]`, directly or through another crate (checked on the PR's result for every author) | `.github/roles.json`, `roles.py` |
| Hook + CI: snapshots | `*.snap` and `snapshots/` are test paths (test writer only). Only the test writer may record or accept snapshots. CI runs `INSTA_UPDATE=no` and fails on committed pending snapshots | `roles.json`, `roles.py`, `lint.sh` |
| Hook: command auto-approval | Per-role `auto_allow_commands` (builder: docker, nc) run without a prompt. Each part of a compound command must match; anything else gets the normal prompt. Dangerous docker and nc flags are blocked for every role | `roles.json`, `roles.py` |
| Reviewer red check | Round 1: any **new test** that passes against the code from before the task, or a test of an `already_holds` criterion that fails | `.claude/agents/reviewer.md` |
| CI `oracle` | Compat tests that do not describe real OpenSearch | `ci.yml` |
| CI `changes` (path filter) | Wasted builds. Rust, lint, deny, oracle and image jobs run only when Rust, build or CI files change. Docs-only changes run only `secrets` and `roles`. When unsure, everything runs: CI files, manual runs and tags | `ci.yml` |
| CI `deny` | Shipped code: jemalloc, licenses, advisories. All code including tests: crates.io sources only. Dev-dependency advisories do not block, because tests are never released | `deny.toml`, `check-sources.sh` |
| CI `lint` | Clippy pedantic, fmt, 500-line limit, lint suppressions (flags passed explicitly, so `Cargo.toml` cannot weaken them) | `.github/scripts/lint.sh` |
| CI `image` size gate | More than 10 % growth without a maintainer's `size-increase-approved` label. The script checks that the label was applied by an admin or maintainer | `.github/scripts/size-gate.sh` |
| CODEOWNERS + branch protection | Merging without a human, for every PR that touches a human-owned path | `.github/CODEOWNERS`, GitHub settings (below) |
| Merge rule | Merging a PR before every check is green, `ci-ok` included | `ci-ok` (required check), agent-studio's `studio` |


### Known gaps (to close as the factory matures)

- **One identity.** The conductor merges with your GitHub token, so its merges look like yours. Fix: a bot account with Write permission for the conductor.
- **Headless shell access.** Under `studio` the role hook does not run, so nothing stops a headless agent's shell command before CI does. Use a GitHub token that reaches only the studio's repositories (see "Where to run it").
- **Bash can write files.** The hook cannot see file writes made by shell commands. The CI `roles` job is the backstop.
- **Trailers are self-declared.** An agent commit without a trailer looks human to CI, and the hook blocks it at commit time, but CI cannot tell. Fix: give each role its own GitHub bot identity and check the commit author, not the trailer.
- **Compile errors count as red.** A test that only fails to compile also passes the red check. The reviewer checks that the failure was for the right reason.
- **Round 1 e2e tests fail trivially** when there is no server yet. They are proven against real OpenSearch by the oracle job instead.
- **The red check is not automated.** `studio` has no red gate yet; the reviewer runs the new tests at the test writer's last commit (`make e2e test`).
- **A later round can edit earlier tests.** The test writer may change any test in any round. The reviewer checks that a round only adds or tightens tests.
- **Shared lockfile.** A test writer's dev-dependency can move a shared crate's version in `Cargo.lock`. The reviewer checks that shipped crate versions did not change.
- **Workspace-inherited versions.** A dev-dependency declared `{ workspace = true }` gets its version from the root `Cargo.toml`, which the builder owns. Declare dev-dependency versions inline in the crate.
- **Helper crates' own dependencies count as shipped for `cargo deny`.** `deny.toml` lists excluded crates by name (only `edgewit-e2e` today), so an advisory in a dependency of an `edgewit-testkit-*` crate blocks like shipped code. Stricter than needed; widen if it gets in the way.
- **The hook allows partial edits.** It cannot see which `Cargo.toml` table an edit touches; CI does.

## GitHub settings (human, one time)

Apply these to `main`, under Settings → Rules → Rulesets:

- Require a pull request before merging, with **0 required approvals** and **review from Code Owners**. With `.github/CODEOWNERS`, a PR that only touches agent-built paths (`crates/`, `tasks/`, `Cargo.toml`, `Cargo.lock`, `docs/architecture.md`, `docs/adr/`) merges without you; any PR touching another path needs your approval. Dismiss stale approvals when new commits are pushed.
- Require **one** status check: `ci-ok`. It fails if any gate failed or was cancelled, and treats gates the path filter skipped as passed. Requiring the individual jobs does not work with path filtering: a skipped matrix job reports a different check name, so the requirement would wait forever.
- Block force pushes and deletions. Require linear history (rebase merge; allow rebase merging under Settings → General → Pull requests).
- Labels and issues: run `studio setup` once in your edgewit clone. It creates the state, priority and studio labels and the "Studio digest" and "Daily scrum" issues. Also create the label `size-increase-approved`.
- Settings → Advanced Security: turn on **Secret scanning** and **Push protection**.
- **Releases:** create a fine-grained personal access token for this repository only, with **Contents** and **Pull requests** set to "Read and write", and save it as the Actions secret `RELEASE_PLZ_TOKEN`. release-plz opens the release PR with it, because a PR opened with `GITHUB_TOKEN` runs no CI and could never get `ci-ok`. Renew it before it expires: the `release-pr` job fails with a clear error without it. The baseline for release-plz is the newest `v*` tag; if none matches the version on `main`, tag the commit that set that version (`git tag vX.Y.Z <commit> && git push origin vX.Y.Z`).
- `ci-ok` covers `secrets` too, so docs-only PRs merge after the secret scan and role check, without a build.
- **If a secret is ever committed:** rotate it first. A pushed secret is compromised even after the history is rewritten. Only then remove it from history.
- Agent bot accounts, when added, get **Write** permission, never Maintain or Admin. That way they cannot approve size growth or change these settings.

## Rollout

0. CI, roles, CODEOWNERS. ✅
1. Test writer and builder against locked tests. ✅ (T-002)
2. Product owner, lead dev, red team and reviewer by hand. ✅ (T-002; the red team is now part of the reviewer)
3. **The conductor**: issue queue, triage without the human, small PRs, auto-merge of agent-built paths. ✅
3b. **`studio`** (this version): agent-studio's conductor runs edgewit, with edgewit's role rules added to its roles.
4. A bot identity for the conductor; then parallel conductors with an atomic claim.
5. Reviewer approval rights: once the reviewer's verdict has matched yours on 20 PRs in a row, narrow CODEOWNERS further.
