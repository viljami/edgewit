# 0208. Words of a query on fields of values, a lone `*`, and `exists` with a pattern

Status: accepted. Spec §5 (`match`, `query_string`, `exists`). Continues ADRs 0026, 0116 and 0202.

## Context

5,000 random query strings on OpenSearch 3.10.1 and Edgewit differed in 45 answers. Following them up showed four wrong answers that gave no error:

| Request | OpenSearch | Edgewit |
|---|---|---|
| `{"exists": {"field": "user.*"}}` | the documents with a field of `user` | nothing |
| `query_string` `*` with `fields: ["user"]` | the documents with a `user` | every document |
| `match` on a number with `1 2` and `"analyzer": "standard"` | 1 or 2 | a 400, and nothing with `lenient` |
| `term` on a number with `"007"` | 7 | a 400 |

## Decision

- **The parser keeps which clause stands alone** (`Occur::Alone`). Lucene returns such a clause as it is, and any other as a `bool` whose
  optional clauses `minimum_should_match` counts, so `dog` and `+dog` are not the same query.
- **`*` is a clause of its own, `Exists`, with a field and a boost.** Which fields it stands for is decided per shard, as for a word.
  `_exists_` is no syntax any more but a field name whose words are looked up as fields, so it takes a boost, quotes and a group.
- **A pattern in `exists` is expanded over the mapped fields on the shard**, the fields a role hides left out. `_id`, `_index`,
  `_seq_no` and `_version` are in every document, so a pattern that matches one of them finds them all; `*` too.
- **The words that a query's `analyzer` makes are each a `term` query** on a field of values, as they were on a `keyword`. A lenient query
  drops only the words that do not fit.
- **Queries read numbers in a text with the reader that documents have** (`java_number`), in `compile/number.rs`.
- **This is breaking.** Two kinds of query strings find fewer documents than before, so it is released in a new major version.

## Checked

75 compat tests on OpenSearch 3.10.1, and the 5,000 random query strings again: every answer is the same, scores to three decimals.

## Consequences

- **Documented divergences:** `exists` with `*` is every document, where OpenSearch answers 400 for its own field `_feature`; hexadecimal numbers
  are refused; on a `long`, `"7d"` is read (spec §5).
- An `exists` query on a field of a `nested` object finds its document outside of a `nested` query too, as before.
