# 0228. `search_as_you_type`

Status: accepted. Spec §4 (mappings).

## Context

A `search_as_you_type` field `f` is a `text` field with hidden fields below it: the runs of 2 to 4 words side by side (`f._2gram`,
`f._3gram`, `f._4gram`), and the first 1 to 20 characters of the longest runs (`f._index_prefix`). A `multi_match` of type
`bool_prefix` over them finds words in any order, and scores those in the order typed higher.

## Decision

- **A flag on `TextField`, not a type of its own.** The field is read, indexed, scored, highlighted and refused as `text` is; the flag
  says which part of such a field it is.
- **The hidden fields are real multi-fields**, added when a mapping is parsed and left out when it is shown. Every query, wildcard in
  `fields` and field rule finds them without a case of its own.
- **Runs come from the one function that joins pairs** for `index_phrases` (ADR 0209), now for any number of words, as Lucene's
  `FixedShingleFilter`: a missing word leaves its space, and synonyms make a run for each choice.
- **Starts are indexed one by one**, never gathered: a text of a megabyte has some 20 MB of them.
- **Phrases and prefixes are looked up as runs**, in one place (`search/runs.rs`): `match_phrase` on `f` reads `f._2gram` or longer, and
  `prefix` up to 20 characters is one term of `f._index_prefix`.

## Checked

1,521 requests answered by both: every score is equal. 8 compat tests, recorded on OpenSearch 3.10.1: parameters, documents, updates of the
mapping, what somebody types, phrases, synonyms and gaps, other queries, highlights, `_analyze` and `_mapping/field`.

On 100,000 titles of 8 words, one shard and one segment, the best of 4 runs in ms:

| Typed | Query | Edgewit | OpenSearch 3.10.1 |
|---|---|---|---|
| one letter | `bool_prefix` over three fields | 0.9 | 3.2 |
| a word and a letter | `bool_prefix` over three fields | 3.7 | 11.8 |
| two words and two letters | `bool_prefix` over three fields | 4.9 | 4.8 |
| one letter | `match_phrase_prefix` | 2.6 | 7.7 |
| two words and two letters | `match_phrase_prefix` | 0.6 | 1.7 |

The index takes 118 MB (OpenSearch 193 MB); as plain `text` it is 6 MB. A document of 1 MB takes 2.5 s (OpenSearch 2.0 s).

## Consequences

- At most 1,000 runs start at one word, when a text has several synonyms at several places. OpenSearch refuses such a document.
- The remaining differences are listed in spec §4.
