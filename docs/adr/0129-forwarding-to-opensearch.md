# 0129. Forwarding an index to a central OpenSearch

Status: accepted. Spec §5 (Edgewit-only endpoints), §6 (`forward.targets.*`). Builds on ADR 0074 and ADR 0088 (the
change feed), and ADR 0087 (cross-cluster replication, whose job this one resembles).

## Context

Edgewit runs at the edge, and most of its users have an OpenSearch in the middle. Getting documents from one to the
other took a second program: a shipper that writes twice, or a follower of the change feed that everyone writes for
themselves. Cross-cluster replication does not help, because Edgewit and OpenSearch do not speak each other's
transport protocol.

The change feed already lists each document's latest state and each delete, in order, from a cursor. What is missing
is the client that sends them on, remembers where it was, and says how it is doing.

## Decision

**A rule names what goes where.** OpenSearch has no API for this, so it is Edgewit's own, under `_edgewit/_forward`.
An index name cannot start with `_`, so no index is hidden by it.

| Request | Does |
|---|---|
| `PUT /_edgewit/_forward/{name}` | creates or replaces a rule |
| `GET /_edgewit/_forward`, `GET /_edgewit/_forward/{name}` | the rules with their status |
| `POST /_edgewit/_forward/{name}/_pause`, `_resume` | stops and starts it |
| `DELETE /_edgewit/_forward/{name}` | removes it; the target keeps its documents |

```json
{"index": "logs-*", "target": "central", "target_index": "site7-{index}", "batch_size": 1000, "on_error": "stop"}
```

`index` is a name or a wildcard pattern, matched again on every run, so new indices join by themselves. `target_index`
is the same name unless given; `{index}` stands for the source's name, and a pattern's `target_index` must contain it.

**A target is configured on the node, not in the API.** `forward.targets.<name>` holds `url`, `username`, `password` or
`password_file`, and `ca_file`. A rule can only name one. So whoever may write rules cannot make a node open
connections of their choice or send it other secrets, and no password is in the cluster state, an API answer or a log.
Redirects are not followed. In a cluster every node that can be the cluster manager needs the same targets.

**The cluster manager forwards**, once a second, as it replays followers (ADR 0087). A single node is its own manager.
It reads up to 10,000 changes per index, sends them with `_bulk` in batches of `batch_size` operations or 10 MiB, and
stores the cursor in `forward.json` when all of them have arrived. The file is published like `replication.json`, and
a new manager goes on from there.

**A document has one version, wherever it is sent from.** Each operation carries `version_type: external_gte` and a
version made of the shard's primary term and the change's `_seq_no`: `(term - 1) * 2^40 + _seq_no`. It grows with every
write of a document, a failover included. So sending a page twice changes nothing, and an older state never replaces a
newer one. The document's own `_version` would not do: it starts again at 1 once a delete is forgotten.

**After a failover the last 1000 operations of a shard are sent again.** The feed can show a write that its replicas
do not have yet. If the primary then dies, the new one gives the same `_seq_no` to another write, behind the cursor. A
shard has one batch of at most 1000 operations under way at a time, so going back that far covers it. The cursor
stores each shard's primary term to notice.

**What the target refuses.** An unreachable target, a 5xx, a 429, a refused password or an item refused for the state
of the target (403, 404) is tried again, at first after a second and then up to a minute apart: status `retrying`. A
document the target cannot take (400) or already has in a newer version (409) will not get better by itself. With
`on_error: stop`, the default, its index stops there: status `stopped`, with the document and OpenSearch's error. With
`skip`, it is counted and left out.

**When the feed has expired** (more than 10,000 deletes behind, ADR 0074), deletes are lost, so the index stops too.
`_resume` then reads it from the start.

**The rule reads as the user who wrote it.** That user needs `cluster:admin/edgewit/forward/put` for the rule and
`indices:data/read/changes` on the indices, without document- or field-level restrictions. Both are checked when the
rule is written, and the second on every run. The rule is written on the cluster manager, so a node that forwards such
a request there sends the user with it, as it does for restricted users (ADR 0040).

## Consequences

- An edge node needs no second program to fill a central OpenSearch, and catches up by itself after an outage.
- The target's `_version` is the number above, not the document's `_version` in Edgewit.
- Deleting an index in Edgewit deletes nothing at the target, and neither does `index.data.retention`: a small edge and
  a long central history are the usual pair.
- An index deleted and created again under the same name starts from low versions. Documents with ids the target
  already has are refused there (409) and stop the rule. Delete the target's index, or use another name.
- A write that Edgewit never acknowledged can reach the target, if the feed showed it before its primary died. The
  next write of that document corrects it.
- Mappings, templates and settings are not forwarded: create the template at the target first, or let it map the
  fields itself.
- Each read of the feed scans the shard (ADR 0074, milestone 2), so a large index costs CPU while it is written to.
