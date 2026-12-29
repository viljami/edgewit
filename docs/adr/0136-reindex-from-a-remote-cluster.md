# 0136. Reindex from a remote cluster

Status: accepted. Spec §5 (`POST /_reindex`), §6 (`reindex.*`). Builds on ADR 0025 (reindex), ADR 0041 (tasks) and
ADR 0129 (the TLS and HTTP client of forwarding).

## Context

Someone who moves from OpenSearch to Edgewit has documents to bring along. Snapshots do not help: OpenSearch's hold
Lucene files. OpenSearch's own answer is `_reindex` with `source.remote`, which reads another cluster over HTTP.

It also makes a node open connections because a request says so. A user who may write one index could use it to reach
services only the node can reach, such as a cloud's metadata address, and to read what they answer.

## Decision

**The request is OpenSearch's.** `source.remote` takes `host`, `username`, `password`, `headers`, `socket_timeout` and
`connect_timeout`. The query and `_source` go to the remote as they are. One scroll reads the documents, so `slices`
above 1 is refused with OpenSearch's error.

**The way back is OpenSearch's own `_reindex`.** It scrolls through Edgewit with `sort=_doc:asc`, `version=false` and
`allow_partial_search_results=false` in the URL, so `_search` takes these as OpenSearch does. The last one is a promise:
a missing shard fails the search, and with it the copy, instead of leaving documents out.

**Nothing is allowed until the configuration names it.** `reindex.remote.allowlist` holds `host:port` patterns and is
empty by default. A list that allows every address stops the start, as in OpenSearch.

**The address is checked too, once.** OpenSearch checks the name only. Edgewit resolves the name, checks the addresses
and connects to those, for the whole copy. An address of this machine or its link must be on the list itself, unless
the request names the address or `localhost`. So an allowed name that someone points at `169.254.169.254` leads
nowhere. Redirects are not followed.

**The login stays in memory.** The password and the headers' values are never logged, and are not in the task's
description, an error, the cluster state or an audit event. OpenSearch's plugin writes the request body into its audit
log; Edgewit replaces these fields with `__SENSITIVE__`.

**No new HTTP client.** The connection is the workspace's `hyper` and `rustls`, HTTP/1.1, with the TLS configuration
that forwarding and the audit sinks use. A request that was sent is never sent again on a new connection, because a
scroll that is asked twice skips a batch. A 429 is asked again up to 10 times, after OpenSearch's pauses. (ADR 0467
asks again after more failures, and checks that no batch was skipped.)

**A lost shard is a failure.** The remote's `_shards.successful` is compared with `total`. OpenSearch asks for the same
with `allow_partial_search_results=false`, a parameter Edgewit's `_search` does not have, and an Edgewit can be the
remote too.

**In a cluster, the node that is asked copies**, and writes through the cluster's `_bulk`. The other nodes need no
way to the remote, but any node a client may ask needs the allowlist.

**The user needs the right to write the destination.** The source belongs to another cluster, which checks its own
login. A user with document- or field-level restrictions is still refused `_reindex`.

## Consequences

- 10,000 documents copied from OpenSearch 3.10.1 arrive with their ids, routing and `_source`, and the counters equal
  those of a copy within OpenSearch. A test in CI compares them.
- `_version` starts again at 1, as in OpenSearch without `dest.version_type`, which is refused.
- Mappings, templates, aliases and users are not copied. The guide has a script for the first three.
- A copy that is interrupted starts from the beginning. With `op_type: create` and `conflicts: proceed` it leaves the
  documents that arrived as they are.
- Elasticsearch before 7 is refused: its answers have another shape, and nothing here tests them.
