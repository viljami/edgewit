# 0245. Words near each other with `intervals`

Status: accepted. Spec §5. Builds on ADR 0147 (several words at one place).

## Context

`intervals` finds documents by where their words are: "cold" at most two words before "porridge", in any order, not within "hot and cold". A phrase with
`slop` cannot say that. OpenSearch passes the rules to Lucene's intervals, whose answers follow from small choices: which of two overlapping places
counts, in which order the parts are asked, and what is left out when alternatives have different lengths.

## Decision

- **Lucene's sources and iterators, ported one to one.** `intervals::source` is what to look for, as Lucene builds it, and `places` walks the places of
  each source in one document. A tree of `Word`, `Block`, `Ordered`, `Unordered`, `Any`, `Repeat` and `Related` parts gives the same places, the same
  scores and the same text in `_validate/query` and `_explain`.
- **Alternatives of different lengths are pulled up** (`pull_up`): `max_gaps: 0` over "`ny` or `new york`", then `city`, becomes two blocks. Without that,
  the shorter one hides the longer. More than 1024 combinations, or clauses in them, are refused with Lucene's errors.
- **A pattern is a list of words, made for each shard.** `prefix`, `wildcard`, `regexp` and `fuzzy` look up the words of the field once, 128 for each segment
  at most (`max_expansions` for `wildcard` and `regexp`), then read the positions of those.
- **`index_prefixes` is used** by `prefix`, as in OpenSearch: the start of a word is one term there.
- **The score** is `1 - 1 / (1 + S)` times the boost, where `S` adds up 1 / (width - least width + 1) over the places. Neither the length of the text nor how rare a
  word is counts.
- **The rules stay a tree of their own** (`Rule`) until a shard compiles them, so a node sends them on like any other query.

## Where Edgewit differs

- A `script` in `filter` is a 400: Edgewit has no `painless`.
- A `match` whose text has no words, and an `all_of` without rules, find nothing beside other rules. In OpenSearch the shard fails with `Sub-iterators of
  ConjunctionDISI are not on the same document!`.
- An alias of a field finds what the field finds. OpenSearch finds nothing.
- An unknown `analyzer` in `wildcard` and `fuzzy` is a 400 that names it, not a `NullPointerException`. In `match` and `prefix` both servers use the field's own.
- `_validate/query` shows a `regexp` as it was written (`f.*`), not as Lucene writes it (`\f(.)*`).

Odd, but the same: a `filter` beside `use_field` splits its text as that field does, then looks for the words in the query's own field. `highlight` marks the
words wherever they are, not only in the places that matched. An empty `prefix` leaves out words of one letter on a field with `index_prefixes`.

## Checked

15 compat snapshots recorded on OpenSearch 3.10.1, and 1,500 random queries, up to 3 rules deep with synonyms, stop words, filters and patterns, against 120 texts: the
same documents with the same scores. The core tests have 144 more with OpenSearch's answers, 34 of them written by hand.

## Consequences

- Nothing changes on disk. Any `text` field with positions can be asked; `match_only_text`, `index: false` and `index_options: freqs` are refused, as in OpenSearch.
- `places` is the base for `span_*`, whose places Lucene walks in the same way but counts otherwise.
