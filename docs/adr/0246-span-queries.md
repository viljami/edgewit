# 0246. The `span_*` queries

Status: accepted. Spec §5. Builds on ADR 0147 (`spans`, for synonyms of several words) and follows ADR 0245 (`intervals`).

## Context

`span_near`, `span_not`, `span_first` and six more find words by where they are, as `intervals` does. They are older, and they score by BM25: a rare word counts more
than a common one. Clients that moved from Elasticsearch still send them. Edgewit had the part of Lucene's spans that a phrase with synonyms needs:
words, phrases without gaps, and alternatives.

## Decision

- **One tree for both.** `spans::part::Part` is what a span is made of: a word, `Near`, `Any`, `Gap`, `Not`, `First`, `Containing`, `Within` and `As` (a masked field). A
  phrase with synonyms and a `span_*` query become the same tree, scored by the same `SpansQuery`. The highlighter uses it too, with matchers in place of terms.
- **Lucene's steps, not its definition.** Which spans count when some overlap follows from how Lucene's iterators move on: an ordered span takes the nearest next word and
  never goes back, and an unordered one moves the word that comes first in its queue. `spans::found` takes the same steps, down to which of two equal places moves first.
  Before it did, 30 of 800 random queries had another score.
- **The score** is BM25 with the sum of 1 / (1 + width) as the frequency, and the idf of every word added up, without those of `exclude`. Width is the number of words between the
  parts in order, and the length of the whole window in any order, as in Lucene.
- **A masked field scores in the field of the query around it**, and in its own when it is by itself.
- **`span_multi` looks up the words of the field once for each shard**, 1024 at most, then reads the positions of those. A `prefix` on a field with `index_prefixes` reads one term.
- **The rules stay a tree of their own** (`span_query::Rule`) until a shard compiles them.

## Where Edgewit differs

- `span_term` on a field whose values are no words (a number, a date, an address, a flag, a `wildcard`, `_id`) is a 400 that names the field and its type. OpenSearch names the Java class
  of the query that it built, or for a flag and `_id` fails with a 500 about positions.
- A `span_gap` outside `span_near` is a 400 that says so (OpenSearch: a 500, or `failed to create query: null`). Gaps alone find nothing (OpenSearch: a `NullPointerException`).
- Spans masked as a field without texts find nothing (OpenSearch: a `NullPointerException`, unless the field is a `keyword`).
- A scoring `rewrite`, such as `top_terms_10`, inside `span_multi` is a 400, as it is outside.
- `highlight` marks what the spans are made of. OpenSearch's `unified` highlighter forgets the `exclude` of a `span_not`, and marks more than its `plain` one, which Edgewit
  agrees with there.

Odd, but the same: `case_insensitive` of a `prefix` in `span_multi` does nothing; a word on a `keyword` field finds nothing when no document has it, and is a 500 when one has; only the
outermost query may have a `boost`, but one on the query in `span_multi` is dropped without an error.

A field that the user's role hides or masks is not mapped for that user, so its words are never looked up, and spans masked as it find nothing.

## Checked

11 compat tests recorded on OpenSearch 3.10.1; 1,900 random queries, up to 3 levels deep, on 120 texts, all with the same documents, scores and text in `_validate/query`. The core
tests have 130 queries with OpenSearch's answers and 71 refusals with their texts.

## Consequences

- Nothing changes on disk.
- `ErrorKind::RuntimeException` is new, for a `span_multi` of more than 1024 words, which OpenSearch answers with a 500.
