# 0146. `match_none`, `dis_max`, `boosting` and `function_score`

Status: accepted. Spec §5 (queries). Builds on ADRs 0008, 0011, 0040 and 0117.

## Context

A shop ranks its products by the words and by their rating, an events page by how near the date and the place are. In
OpenSearch these are `function_score` queries. `dis_max` takes the best of several queries, `boosting` demotes some matches
instead of dropping them, and clients that build queries send `match_none` for an empty choice. Edgewit answered all four
with `unknown query`.

## Decision

- **Scores are reckoned as Lucene reckons them.** The query's score is an `f32`, the functions and their sums are `f64`, and
  the result is rounded to `f32` once. The boost goes to the query inside, not to the functions, so a `boost_mode` of
  `replace` ignores it.
- **A document is scored when the search takes it** (14.10.0; before, every match of a segment was scored at once, and a
  document without the field failed the search though a `filter` beside the function left it out). `dis_max` and `boosting`
  score on demand too. A function reads the field's columns, so a document's source is not parsed.
- **`min_score` decides what matches**, so its scores are reckoned in a `filter` and for a count too. There nobody asks for
  a score, so a document without one fails the search at once.
- **A score has no way to return an error**, so the scorer leaves the error with the thread's search (`stop::fail`), which
  then takes no more documents. Whoever ran the search reads it with `stop::check`.
- **A single function without a filter is taken as it is**, whatever the `score_mode`: OpenSearch does so, and an `avg`
  would divide its weight away.
- **`random_score` gives the scores OpenSearch gives**: the same hash of the same text, salted with the index's name and the
  shard's number. `_seq_no` is read from the stored document, as it has no column.
- **Distances use what OpenSearch stores.** A place is rounded down to its doc values' 2^32 steps, and the distance is
  Lucene's haversine.
- **An error on a document fails the search.** A negative `field_value_factor` answers 400 with OpenSearch's text. The error
  passes through tantivy inside an I/O error and comes out as it was (`error::carried`).
- **Fields a role hides do not score.** A hidden field is an unmapped one: with `missing`, every document scores that. A
  function on a masked field is refused with a 403, as a sort on it is: the score would tell the value.

## Consequences

- 3,000 random queries that nest `bool`, `dis_max`, `boosting` and `function_score` three deep found the same documents as OpenSearch 3.10.1. In
  2,938 of them every score was the same, in 62 the last digit of some differed: Lucene multiplies nested boosts in another
  order.
- **Documented divergences:** `script_score` is refused with a 400. So are `field_value_factor` and the decay functions on
  `_seq_no`. Where no scores are asked for (a `filter`, `_count`), a `min_score` fails on a document without the field
  even if another clause leaves that document out; OpenSearch fails only when it looks at the document. The error for a `keyword` field names its type and no Java class, and `_validate/query` shows a function as `{}`,
  without its Java address.
