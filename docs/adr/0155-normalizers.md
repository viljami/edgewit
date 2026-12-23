# 0155. Normalizers change a keyword at the index and in the query

Status: accepted. Spec §4 (field types), `_analyze`. Builds on ADR 0140 (custom analyzers) and ADR 0112 (`ignore_above`).

## Context

A `keyword` field keeps a value whole, so `Foo` and `foo` are two values. OpenSearch's `normalizer` parameter makes them one,
with the char filters and token filters of `index.analysis` that change letters and nothing else. The parameter
`split_queries_on_whitespace` makes a `match` on a `keyword` look for each word of its text. Edgewit refused both.

## Decision

- **A normalizer is two analyzers with one name,** built with the index's others: one keeps the text whole, and one splits it
  on whitespace, for the queries on a field with `split_queries_on_whitespace`. OpenSearch's own `lowercase` keeps it
  whole in both.
- **Each filter says whether it only changes letters** (`Filter::normalizes`), as Lucene's `NormalizingTokenFilterFactory`
  marks them. Any other is refused with OpenSearch's words.
- **Values are normalized once, where they leave the document** (`fields::extract`), after `ignore_above` has measured them
  as they were sent. Terms, doc values, `exists`, sorting, aggregations, `collapse` and `fields` then need no code of their
  own. `_source` stays as it was sent.
- **Queries are normalized where they are compiled:** `term`, `terms`, `range`, `prefix`, `fuzzy`, and `wildcard` between its
  wildcards. A regular expression is normalized as if it were text, as OpenSearch does: `lowercase` makes `\W` a `\w`.
  A `match` analyzes its text with the normalizer and then normalizes each term, so a normalizer that changes its own output
  is applied twice, as in OpenSearch.
- **`highlight` shows the normalized value,** as OpenSearch reads it from the doc values.
- **The mapping keeps the name.** A field's normalizer cannot change, and one that the index does not define is refused when
  the mapping is made, or for a dynamic template when a document first needs it. `split_queries_on_whitespace` can change.
- **`multi_match` takes its fields in the order of a Java `HashMap`** (`java_hash`). `cross_fields` searches the fields with one
  normalizer together, and the first of them decides whether the text is split.

## The comparison

CI compares definitions, mappings and their updates, `_analyze`, and 50 queries with their scores, highlights and Lucene forms with
OpenSearch 3.10.1. Before the merge, 6,000 random searches over 13 fields found no difference in hits, scores, highlights,
aggregations, sort values or errors.

## Consequences

- No index changes: the parameters were refused before. To normalize an existing field, create a new index and reindex.
- Upgrade every node of a cluster first. An older node keeps the parameter and does not know what it means.
- **Documented divergences:**
  - `collapse` on a field whose normalizer changes its own output again, such as `a => aa`, leaves groups out.
  - A `condition` filter in a normalizer is refused as a filter Edgewit does not have.
