# 0045. Validate query and explain

Status: accepted. Spec §5. Follows ADR 0011 and ADR 0044. Amended in 3.55.0: `_validate/query` no longer shows a role's
`dls`.

## Context

`_validate/query` tells whether a query is valid on an index and, with `explain`, how Lucene sees it. `_explain` tells
whether one document matches a query and how its score is computed. Both are the next step after `_analyze` when a
search does not find what people expect, and Dashboards' and clients' consoles send them. Until 3.6 Edgewit answered
them with a 404.
<https://docs.opensearch.org/3.10/api-reference/search-apis/validate/>
<https://docs.opensearch.org/3.10/api-reference/search-apis/explain/>

## Decision

Milestone 2 of the debugging APIs (3.6.0) delivers both:

- **`GET|POST [/{index}]/_validate/query`:** the query is parsed, then built on one shard of each index (every shard
  with `all_shards`). A query that does not parse answers `{"valid": false}`, with `explain` its error in Java's
  `Exception[reason]` form; one that does not build on an index answers `valid: false` with the shards counted and the
  error after `[index/uuid]`. `explain` shows each index's query as Lucene's `Query.toString` does: `t:quick`,
  `ConstantScore(k:a)`, `+a -b c #d`, `(q)^2.0`, and the `IndexOrDocValuesQuery` and `ApproximateScoreQuery` OpenSearch
  builds for numbers. `q` and its parameters stand for a `query_string`, which is shown expanded. A body without
  `query` is refused, and with a body the `q` parameters are unrecognized, as in OpenSearch.
- **`GET|POST /{index}/_explain/{id}`:** `matched` and the explanation of the document's score, with the value Edgewit
  scores. Text queries give Lucene's BM25 tree to the last bit: `weight(field:term in doc)`, `score(freq=...)`, the
  boost, the idf from `n` and `N`, and the tf from `freq`, `k1`, `b`, `dl` and `avgdl`; phrases sum their terms' idf
  and show `phraseFreq`. A `bool` sums its matching scoring clauses, a lone `filter` scores 0, and a document that does
  not match answers `<query> doesn't match id <doc>`. A missing document answers 404 with `matched: false`; a body
  without `query` is refused, and a body's query wins over `q`.
- **Permissions:** `indices:admin/validate/query` and `indices:data/read/explain`, on the index (`*` for
  `_validate/query` without one). Both apply alias filters.
- **What a restricted user sees** (measured with OpenSearch 3.10.1 and its security plugin): `_validate/query` validates
  and shows the query with an alias's filter, but without the `dls` query of the user's roles, which may name what the
  user is not to know. No document is read, so nothing is left unprotected. Until 3.55.0, `explain` showed that query.
  `_explain` is refused for a restricted user, where OpenSearch answers for the documents the user may read.

## Consequences

- **Documented divergences:** the `valid: false` error strings carry OpenSearch's first exception but not its nested
  causes and Java stack text; queries whose Lucene form Edgewit does not reproduce (a `query_string` inside other
  queries, geo) are shown by their OpenSearch name (ADR 0261 has the others); inside a `bool`, clauses other than text show Edgewit's own short descriptions; and
  `in <doc>` is the document's number in Edgewit's segment, which may differ from Lucene's.
- A boost of a `bool` or a `dis_max` is explained in each clause, as in OpenSearch (ADR 0483). Until then the parts did not add up.
- **Not supported:** `_explain`'s `routing`,
  `stored_fields` and `_source` parameters. (Both were refused in a cluster until ADR 0091.)
