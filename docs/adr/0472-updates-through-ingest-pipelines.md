# 0472: Updates through ingest pipelines

- Date: 2026-12-29
- Changes: [ADR 0042](0042-ingest-pipelines.md), [ADR 0046](0046-sql-queries.md), [ADR 0079](0079-regular-expressions.md), [ADR 0160](0160-encryption-on-disk.md)

## Context

A document that was indexed went through the pipelines of its index, and one that was updated did not. An index whose pipeline keeps a field out, or a second one up to date, got documents that the pipeline never saw
([#737](https://github.com/viljami/edgewit/issues/737)). OpenSearch 3.10.1 was asked what it does with each kind of update.

## Decision

- **`_update` runs the default and the final pipeline on the whole document that the update leaves.** The node with the shard runs them. A pipeline may ask a model for seconds, so the shard is not locked meanwhile: the update is
  written if the document is still the one that the pipelines ran on, else they run again, up to 100 times. An update that changes nothing runs none, and `get` shows the document before the pipelines, as in OpenSearch.
- **An `update` in a `_bulk` runs them on what it may insert:** the `upsert`, or the `doc` with `doc_as_upsert`, whether the document exists or not. A `doc` alone runs none, `_id` is empty, and a `pipeline` that the action or the request names is
  for an `upsert` only. An update that ends in a pipeline is answered as an `index`. All of it is what OpenSearch does.
- **`_update_by_query` runs them on each match, and takes `pipeline`.** The first batch in which a pipeline fails is the last, also with `conflicts=proceed`.
- **An updated document stays one document where it is.** A pipeline that changes its `_index` or `_id`, or splits it, is a 400 for `_update` and `_update_by_query`. OpenSearch looks for the document in the other place and answers a
  409, but does make a new one there from an `upsert`.
- **A document that a pipeline drops is a `noop`** and stays as it is. OpenSearch does the same in a `_bulk`; its `_update` answers a 500 `class_cast_exception`.

Three more differences from OpenSearch go with it:

- **SQL asks for the rights of its indices alone** ([#879](https://github.com/viljami/edgewit/issues/879)). Edgewit wanted `cluster:admin/opensearch/ql/sql/query` too, an action that OpenSearch does not have, so a role that worked there got a 403 here.
- **`max_determinized_states` of a `regexp` and a `query_string` allows larger expressions,** up to OpenSearch's ceiling of 1,000,000 ([#877](https://github.com/viljami/edgewit/issues/877)). It was read and left aside. A repetition now
  ends once it no longer gets further in the text, so `a{20000}` costs no more than the text is long.
- **Encryption at rest covers `_transform`, `_flow` and `_search_relevance`** when it is turned on for a node that has data ([#765](https://github.com/viljami/edgewit/issues/765)). Before, their files stayed plain until they were next written.

## Consequences

- An index with a pipeline stores other documents after an update than before, which makes this part of a major version.
- An update in an index with a pipeline takes the shard's lock twice, and more often when others change the same document. Without a pipeline nothing changes.
- A too large regular expression is a 400 `query_shard_exception`, as in OpenSearch, where it was a 500. Edgewit counts the states that an expression implies, OpenSearch the work of making an automaton of it. So a limit below 10,000 refuses nothing here, and by default `a{20000}` is refused here and not there.
- While a cluster is upgraded, nodes of an older version write the updates of their shards without pipelines, and refuse `pipeline` of an `_update_by_query`.
