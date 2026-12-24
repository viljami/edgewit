# 0226. `token_count` and `constant_keyword`

Status: accepted. Spec §4 (mappings).

## Context

Two small field types stopped an index from moving over: `token_count`, the number of words in a text, and `constant_keyword`, one
value for all documents of an index.

## Decision

- **Neither is a new type inside.** A `token_count` is an `integer` and a `constant_keyword` a `keyword`, with a marker in the
  field's options, as `wildcard` is (ADR 0197). Queries, sorts, aggregations, SQL and the messages between nodes need no case for
  them. The mapping shows the type that was sent.
- **Words are counted when a document is indexed**, by the field's analyzer. A word that a filter removed counts by its position,
  unless `enable_position_increments` is `false`.
- **The constant is indexed in every document**, as if the document had sent it. A term that every document has takes few bits per
  document, and every query works unchanged. OpenSearch answers from the mapping instead. We gave up that a field added later
  applies to older documents at once; `_update_by_query` gives it to them.
- **Sorts and aggregations of a constant read its value.** OpenSearch 3.10.1 reads the index's name there, which looks like a
  mistake, and copying it would make `terms` on `env` show `logs-1`.

## Checked

6 compat tests, recorded on OpenSearch 3.10.1: parameters, documents that fit and do not, queries, sorts, aggregations and updates of
the mapping.

## Consequences

- The remaining differences are listed in spec §4.
- `_source` does not show a constant that the document did not send, as in OpenSearch.
