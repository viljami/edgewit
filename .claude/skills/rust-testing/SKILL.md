---
name: rust-testing
description: Edgewit test conventions — rstest for cases and fixtures, insta snapshots for payloads, and where snapshot expectations may come from. Use whenever writing, reviewing or debugging Edgewit tests.
---

# Edgewit test conventions

Goal: **little boilerplate, strong assertions.** Use `rstest` for structure and `insta` for payload shape. Snapshots are test expectations, so they follow the same locking rules as test code.

## Dependencies (test writer adds them as `[dev-dependencies]`, versions inline)

```toml
rstest = "0.26"
insta = { version = "1", features = ["json", "redactions"] }
```

## rstest

- **Table-driven cases:** one `#[case]` per OpenSearch doc example or edge case. Name the test and its cases after the behavior, never after task or criterion ids:
  ```rust
  #[rstest]
  #[case::greater_than("gt", 10, 4)]
  #[case::less_or_equal("lte", 10, 6)]
  #[tokio::test]
  async fn range_query_bounds(#[case] op: &str, #[case] bound: i64, #[case] hits: u64) { … }
  ```
- **Fixtures** for setup: a running target, an index with a mapping, a temporary data dir. Fixtures are named for what they give you (`index_with_numbers`), not how they build it. Where a fixture lives depends on who uses it:
  - one test file: in that file;
  - one crate's integration tests: a `tests/common/` module;
  - e2e only: `crates/edgewit-e2e/src/`;
  - **more than one crate:** a test helper crate, `crates/edgewit-testkit-<purpose>/`, used from `[dev-dependencies]` only. A helper crate may have its own `[dependencies]`, other helper crates included. Reuse or extend an existing helper crate before creating one; keep each one small and single-purpose. You may create these crates: see "Shared test helpers" in the test writer's instructions.
- Do not repeat a setup in several tests; turn it into a fixture. Do not copy a fixture or helper into a second crate; move it into a helper crate. Do not turn a single assertion into a case table.

## insta

- **Assert the acceptance criterion explicitly, and snapshot the shape.** An explicit `assert_eq!` covers the value that the task's `then` names. `assert_json_snapshot!` pins the rest of the payload, so unexpected fields or changed types are caught.
- **Redact volatile fields** with the shared settings helper in `edgewit-e2e`. Covers: `took`, generated `_id`s, `cluster_uuid`, node names, `version.build_*`, timestamps. Never redact a field the task asserts.
- **One snapshot per behavior**, named after it (`update_merges_doc`), never after a task or criterion id. Keep each under about 100 lines. Sort arrays whose order OpenSearch does not specify before snapshotting.
- **Inline snapshots** (`@r#"…"#`) for small payloads in unit and integration tests. File snapshots (`snapshots/*.snap`) for e2e payloads.

## Where an expected snapshot may come from

| Step | Compat tests (`edgewit-e2e/tests/compat`) | Everything else |
|---|---|---|
| **RED** (before implementation) | **Recorded from real OpenSearch:** `INSTA_UPDATE=always make oracle`, then read every new `.snap` and commit it. The same snapshot must then match Edgewit: that *is* the compatibility proof. | **Written by hand** from the spec or task (inline snapshot or explicit asserts). **Never** recorded from Edgewit's output: that tests nothing. |
| **HARDEN** (follow-up PR, code already green) | Same as RED. | Recording from Edgewit is allowed: these are characterization tests. Read each snapshot before committing it. |

- Commit only `.snap` files. Pending `.snap.new` or `.pending-snap` files fail CI (`lint` job). So does a `.snap` file that no test uses any more: delete or rename it with its test. `.github/scripts/check-snapshots.sh` (`lint` job) finds those without running tests, so run it before committing, also in RED; `cargo insta test --unreferenced=reject` in the `test` and `image` jobs checks again after green runs.
- CI runs with `INSTA_UPDATE=no`: it never writes or accepts snapshots.
- Only the test writer may record or accept snapshots. For anyone else, a failing snapshot is a test failure like any other. The builder treats a wrong-looking snapshot as `test-suspect` and never edits it.

## Reviewer checklist

- Every snapshot diff is a test change. Is it explained by the task, and for compat tests, was it recorded from the oracle?
- Is a criterion's value asserted explicitly, or does it hide inside a large snapshot?
- Is there boilerplate that should be a fixture or a `#[case]` table?
- Is each test in the file for the feature it tests, and named after its behavior, with no task or criterion ids?
- Is a helper copied between crates where a shared helper crate (new or existing) would do? Does a shipped crate depend on a helper crate outside `[dev-dependencies]`, directly or through another crate?
