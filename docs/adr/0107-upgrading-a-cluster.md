# 0107. Upgrading a cluster node by node

Status: accepted. Spec §3 (cluster mode), §7 (tests). Builds on ADR 0023 (replicas) and ADR 0051 (a replica waits for
its node).

## Context

Nodes of two releases run side by side while a cluster is upgraded. They exchange cluster state, writes, search
partials and whole shards, and the new release opens a data directory the old one wrote. Nothing checked any of that:
a change to a message or to a file could pass every test and still lose data on the first upgrade.

## Decision

- **A cluster is upgraded one node at a time**, from one release to the next, with the cluster `green` between nodes.
  Writes and searches go on through the other nodes.
- **CI does it for every pull request.** The end-to-end test `upgrade` starts three nodes of the newest published
  image, with users and transport TLS on, replaces them one at a time with the image built from the pull request, and
  compares every copy of every index with what its writers were told. It runs in the `image` jobs, on amd64 and arm64.
- **One node is killed, not stopped,** and one written index has no replicas and no refresh. The new release then has
  to replay a write-ahead log the old one wrote, and no replica can hide what it did not read.
- `EDGEWIT_PREVIOUS_IMAGE` names another image to start from. By default it is `latest`, which is still the release
  before while CI runs, because a release is published only once its CI has passed. When the CI of an older release runs
  again after a newer one was published, it is the newest release before that older one whose image can be pulled.

## Consequences

- A pull request that changes a stored format or a message between nodes must read the last release's form too, or
  this test fails.
- Upgrades that skip releases are not tested.
- An older release refuses to start on data that a newer one wrote (ADR 0134).
