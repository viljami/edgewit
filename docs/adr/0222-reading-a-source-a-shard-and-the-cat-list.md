# 0222. Reading a source, the shards behind a search, and the `_cat` list

Status: accepted. Spec §4 (documents, `_search_shards`, `_segments`, `_shard_stores`, `_cat`).

## Context

Clients read a document's source alone (`GET /{index}/_source/{id}`), and tools that move or debug shards read
`_search_shards`, `_segments` and `_shard_stores`. Edgewit had none of the four, and `GET /{index}/_doc/{id}` refused ten of
OpenSearch's parameters. `GET /_cat` and `_cat/tasks`, which people type by hand, were missing too.

Comparing them showed three faults that were there before: `filter_path` also filtered errors, so a client with
`?filter_path=hits` never saw why a request failed; `Location` of a new document lacked its `routing`; and a path that ends
with a slash (`GET /logs/`) was refused.

## Decision

- **A read is one lookup.** `_doc`, `_source`, their `HEAD` and `_mget` share the parameters `version`, `version_type`,
  `stored_fields`, `realtime`, `refresh` and `preference`. `realtime=false` reads what the last refresh made searchable.
- **A wrong version is found out after the security filter.** A user whose role hides the document gets a 404, never a 409
  that would tell them it exists.
- **`_search_shards` asks the code that searches.** The copies, their order and `preference` come from the choice a search
  makes, so the answer is what a search would do. Without a preference it lists them in turn, not by the figures of the
  adaptive choice, which change with every search.
- **`_segments` asks what `_cat/segments` asks.** Every data node lists its own segments over the transport path that is there
  already.
- **`_cat/tasks` is `_tasks` as a table.** In a cluster the node asks the others for `GET /_tasks` and renders the answer.
- **Slashes at the end of a path go before anything reads it,** the security layer included, so a permission is never
  checked for another path than the one that runs.
- **`GET /_cat` needs a login and no permission,** as in OpenSearch: it shows nothing of the cluster.

## Checked

63 compat tests on OpenSearch 3.10.1 and on Edgewit, nine tests of the APIs on a cluster of four nodes, and the sweep that asks
every endpoint for documents and fields a role hides.

## Consequences

- `parent_task_id=-1` in `_tasks` is a 400, as in OpenSearch. It selected every task before.
- **Documented divergences:**
  - Segments of Edgewit are tantivy's: `_0`, `_1` and so on by their place, with their documents, deleted documents and bytes.
    `verbose` adds nothing, as tantivy keeps no memory for each segment.
  - A copy's `allocation_id` stays the same for as long as the node holds it; `legacy_version` and store exceptions do not occur.
  - `_search_shards` shows the filter of an alias as it was written; OpenSearch shows it with every default filled in. A body
    (`slice`) is refused.
  - `stored_fields` finds no field, as Edgewit keeps `_source` only.
  - `_cat/tasks` has neither `resource_stats` nor the `X-Opaque-Id` of a task: they are empty. `_cat/pit_segments` does not exist.
