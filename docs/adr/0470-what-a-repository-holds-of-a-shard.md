# 0470: What a repository holds of a shard

- Date: 2026-12-29
- Changes: [ADR 0142](0142-remote-backed-storage.md)

## Context

With remote-backed storage every shard has its commits and its log in a repository. `GET /_remotestore/stats` tells what the uploads did, but only while the node with the primary is there. Before
`_remotestore/_restore` one wants to know what it would bring back. OpenSearch answers that with `GET /_remotestore/metadata/{index}[/{shard}]`.

## Decision

- **The node that is asked reads the repositories itself.** So it answers also when the node of a shard is lost.
- **The answer has OpenSearch's form,** with Edgewit's names and files: at most five commits and five parts of the log, and the newest of each. Edgewit removes a commit once the next one is uploaded, so there is mostly
  one.
- **A commit says up to which `_seq_no` it holds the shard** (`next_seq_no`), and a part of the log which it holds (`min_seq_no`, `max_seq_no`). OpenSearch has generations of its log and of Lucene's
  segments there, which Edgewit has not. Edgewit's files have no `checksum` in the commit.
- **An index that is not remote-backed** counts as a failure of each of its shards, one of which is named, as in OpenSearch. A comma list is taken for one name there, so it is a
  404 here too. A shard number that the index has not is shown empty.

## Consequences

The permission is OpenSearch's, `cluster:admin/remote_store/metadata`.
