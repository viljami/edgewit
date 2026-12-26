# 0300. Sparse vectors in a query

Status: accepted. Spec §4 (search pipelines) and §5 (queries). Builds on ADR 0233 (`rank_features`) and ADR 0228.

## Context

A sparse model gives a text words with weights, also words that the text does not have: "sneakers" gets some of `shoe`. Documents
keep them in a `rank_features` field, and `neural_sparse` of OpenSearch's neural search plugin finds them by the words of a
question. The question's words come from the application (`query_tokens`), from an analyzer or from a model.

## Decision

- **`neural_sparse` becomes a `bool` of `rank_feature` clauses**, each `linear` with the weight of its token as its boost, on
  every index it reads. Scores, explanations and limits are those of the queries that are there.
- **An `analyzer` makes tokens of `query_text`**, with the weights that the filter `delimited_payload` leaves with them. The
  default analyzer of OpenSearch, `bert-uncased`, comes with a model that the operator installs. OpenSearch without that model
  answers that there is no such analyzer, and so does Edgewit.
- **`neural_sparse_two_phase_processor` rewrites the search**: the query keeps the tokens that weigh much, and a `rescore` adds
  the others to the best hits. OpenSearch does the same, so scores are equal. Hits with light tokens alone are not found.
- **`sparse_vector` stays refused.** It is an approximate index for millions of documents (SEISMIC), larger than the shards that
  Edgewit is for.

## Checked

305 searches with whole errors, on one shard and three. Edgewit's own tests read the list, and the compat tests ask OpenSearch
and Edgewit.

## Consequences

- Nothing changes on disk. In a cluster, upgrade every node first: an older one refuses the query.
- **Documented divergences:** a `model_id` without `query_tokens` is refused. A payload of fewer than four bytes is an `illegal_argument_exception`, where OpenSearch names a `buffer_underflow_exception`. The two-phase processor refuses a `query_text`, as
  only the shards know the tokens of its analyzer. A field alias is followed, where OpenSearch finds nothing. A parameter of the
  processor that is no number is a 400 (500 in OpenSearch).
