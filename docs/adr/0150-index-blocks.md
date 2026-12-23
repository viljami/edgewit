# 0150. Index blocks

Status: accepted. Spec §4 (index settings), §5 (errors). Builds on ADR 0056 (the flood stage block) and ADR 0133 (the
blocks of a whole cluster).

## Context

`index.blocks.read_only`, `read`, `write` and `metadata` protect an index that is finished: last month's logs, an index
that is about to be shrunk or cloned, one that a tool must not change while it is copied. Edgewit refused the settings
and had no `PUT /{index}/_block/{block}`. `_shrink`, `_split`, `_clone` and ISM's `read_only` action all start with
`index.blocks.write`.

## Decision

- **One table says what each block refuses** (`settings/blocks.rs`). Each request asks for a level: writing documents,
  deleting documents, reading documents, reading metadata or changing metadata. The error names every block that refuses
  the level, for every index of the request, as OpenSearch's does.
- **The check runs where the index is resolved:** in the catalog for changes, under the lock that commits them; on the
  primary's node for writes; and on the node that plans a search. A search or point in time opened before a read block
  goes on, as in OpenSearch.
- **A change that only sets or lifts one block on metadata passes that block**, as in OpenSearch. With another setting
  beside it, it is refused.
- **`_block` is the same change as the setting**, in one commit, so both go through one path in a cluster.
- **Edgewit's own jobs keep to the blocks.** Retention waits while deletes are refused, and an ISM `delete` or
  `rollover` of a `read_only` index fails with the block's error and is tried again.
- **A restored index gets its blocks last.** A restore writes documents as a client does, so it creates the index without
  the blocks and turns them on once every document is in. Moving a single node's indices into a cluster does the same.
- **Every node must run 7.8.** An older primary does not know the setting and would go on writing, so turning a block on
  is refused until the last node is upgraded. Lifting one always works.

## Consequences

- **Divergences:** the flood stage block still refuses only document writes (ADR 0056), where OpenSearch's also refuses
  deleting documents and changing metadata. `_delete_by_query` and `_update_by_query` on an index with a write block
  answer with the block as the error, where OpenSearch lists it once for each document under `failures`; the status is
  403 in both.
- A `metadata` block on one index refuses every request that lists all indices, `GET /_cat/indices` included, as in
  OpenSearch. The tests of this block run on a server of their own for that reason.

## Alternatives

- One layer in front of the API, as for the cluster's blocks (ADR 0133): a search by alias or a `_bulk` line names its
  index only after it is read, and a check there could disagree with the change that follows it.
