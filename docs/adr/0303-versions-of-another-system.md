# 0303. Versions of another system, `op_type` and `require_alias`

Status: accepted. Spec §5 (document APIs). Follows ADR 0105.

## Context

A connector that copies a database into a search index sends each change with the number that the database gave it, as
`version` with `"version_type": "external"`. When two changes of a row arrive in the wrong order, the late one is
refused. A Kafka sink connector does so with the offset of a record, and `_reindex` does with `dest.version_type`. Edgewit answered all of them with
a 400. It also refused `op_type` and `require_alias` in `_bulk`, and took a `null` in an action line for the text "null", so
`{"index": {"_id": null}}` wrote a document called "null".

## Decision

- **The version is decided where the write is,** under the shard's lock, against the document or its tombstone. `external` (also
  called `external_gt`) takes a higher version than the last one, `external_gte` also the same one. The document gets the version
  sent. A deleted document's version counts as long as its tombstone is kept.
- **Nothing changes on disk or between nodes.** The WAL has had each operation's version from the start, and replicas,
  recovery and followers take it from there. In a cluster the version goes along in the URL or the action line.
- **They belong to the conditions of a write** (`IfMatch`), next to `if_seq_no`. A change that carries an external version is
  `Change::Versioned`, which the shard's writer unpacks: it alone knows the tombstones.
- **`version` without a `version_type` is refused,** as in OpenSearch: Edgewit counts those itself. -3 stands for any version and -4
  for "there is no document".
- **`op_type: create`** makes an `index` action a `create`, in the answer too. Any other text changes nothing.
- **`require_alias`** in a URL or an action line fails a write to a name that is no alias, and creates no index. A delete goes
  through any name.
- **Values in an action line** are read as OpenSearch's parser does: `null` is none, a list or an object is a 400, and an empty
  `_id` fails its item.
- **`_reindex` takes `dest.version_type`,** also from a remote: the copies keep the versions of their documents.
- **Major version** with 23.0, for the values in action lines that are now refused.

## Checked

183 requests in their order with OpenSearch's answers, asked of both servers by the compat tests. A cluster test sends versions
to nodes without the shard.

## Consequences

- **Documented divergences.** `_reindex` accepts `require_alias` in its URL and does not check it. With several bad actions in one
  `_bulk`, the 400 names the first one alone.
- A document that a `split` processor would divide cannot have a version of another system, as it cannot have `if_seq_no`.
