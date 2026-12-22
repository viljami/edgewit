# 0134. An older release refuses newer data

Status: accepted. Spec §3 (node and cluster APIs). Amends ADR 0107 (upgrading a cluster) and ADR 0019 (`node.json`).

## Context

Nothing stopped an older Edgewit from starting on a `data_dir` that a newer one had written. It does not know the newer
formats, so it could fail halfway through its start, or read a file wrongly and lose documents.

OpenSearch keeps the version next to the node id and refuses to start: "cannot downgrade a node from version [X] to
version [Y]" (`NodeMetadata.upgradeToCurrentVersion`). `opensearch-node override-version` overrides it.

## Decision

- **`<data_dir>/node.json` records the release that last started there**, as `version` next to the ids.
- **An older release exits with code 1 and OpenSearch's message**, before it reads or writes anything else in
  `data_dir`. The newer release still starts there.
- **Any newer version is refused, a patch too**, as in OpenSearch.
- **The version is recorded before anything else is written**, so a crash during the first start of a new release does
  not leave newer files under an older version.
- **A `node.json` without a version is accepted** and gets one: a release before vNEXT wrote it.
- **The override is to set `version` in `node.json` by hand.** A command of its own can come when someone needs it.

## Consequences

- The way back is a snapshot from before the upgrade, or the newer release.
- Releases before vNEXT do not check. Going back to one of them is still not prevented.
- OpenSearch also refuses data that is more than one major version old. Edgewit does not: old data starts as before.
- Data from a build of `main` carries the last release's version, so that release does not refuse it.
