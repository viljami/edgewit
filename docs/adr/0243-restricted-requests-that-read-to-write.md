# 0243. Document- and field-level security in point in time, `_reindex` and by-query requests

Status: accepted. Spec §6. Extends ADR 0040.

## Context

A user whose roles restrict documents or fields (`dls`, `fls`, `masked_fields`) got a 403 from every point in time,
`_reindex`, `_delete_by_query` and `_update_by_query`. OpenSearch 3.10.1 with its security plugin answers them. It was
asked with three users of one index, one restriction each:

| Request | `dls` | `fls` | `masked_fields` |
|---|---|---|---|
| Search of a point in time | the user's documents, also in one the admin opened | without the hidden fields | masked |
| `_reindex` | copies the user's documents | copies without the hidden fields | copies the masked values |
| `_delete_by_query` | deletes the user's documents | deletes what matches | deletes what matches |
| `_update_by_query` | updates the user's documents | **writes them back without the hidden fields** | **writes the masked values back** |
| `GET` of a document changed since the refresh | answers it as the refresh left it | the same | the same |

A search of a point in time names no index. OpenSearch checks the permissions of its user on the indices of the point in
time. Edgewit asked for `indices:data/read/search` on every index, so a user of `logs-*` could open one and not search it.

## Decision

- **A point in time holds what is stored, and each search of it applies the roles of its own user.** On one node
  `restrictions::apply` puts the user's query, hidden fields and masks on the shards of the context. In a cluster the
  coordinating node sends the user with each page (`Ask::PageAs`), and every node applies them to its own shards. A node
  too old to know that message answers 400: the search fails, it never runs without the restrictions. What a search
  refuses, such as a sort by a masked field, a search of a point in time refuses too.
- **The permissions are checked where the point in time is known.** The security layer lets a `/_search` with `pit` and a
  `DELETE /_search/point_in_time` with ids pass when the user may not run them on every index. The handler then checks
  `indices:data/read/search` or `…/point_in_time/delete` on each index of the context (`bodies::allow_on`). The layer
  reads `pit` with the search's own function, so the two cannot disagree on what a body is. A request forwarded to the
  node that holds the context always carries its user.
- **Matches are read from the snapshot the query ran on** (`edgewit-core::matches`). `_reindex` copied the newest version
  of each match, which the user's query may not match any more. It now copies what the last refresh left, as OpenSearch does.
- **A by-query request changes only the version its query saw.** Each write carries the match's `_seq_no` as a condition
  (ADR 0105). This changes the answer for every user: a document written after the last refresh used to be deleted with
  the old one, and is now a version conflict, as in OpenSearch. As there, the batch with the first conflict is finished,
  and every conflict in it is listed.
- **A document a query must match is read by id from the last refresh.** `GET` and `_mget` checked the `dls` query on the
  refreshed version and answered the newest one. A document that had just left the user's documents showed its new
  content for up to a refresh interval. Without `dls` they stay real-time, also under `fls` and masks.
- **`_update_by_query` runs under `dls` and is refused under `fls` and `masked_fields`**, with a 403 that says why.

## Consequences

- **Documented divergences:** OpenSearch's `_update_by_query` destroys the hidden and masked values of what it updates;
  Edgewit refuses it. A `GET` under `fls` or masks alone is real-time. `_reindex` creates a missing destination with the
  source's mappings, without the hidden fields.
- In a cluster with nodes of an older release, a restricted user's search of a point in time fails when it needs one of
  them. Upgrade every node first.
- A role with `crud` and `dls` now deletes by query, limited to its documents. Before, it could delete any document by
  id, as in OpenSearch, and still can.
