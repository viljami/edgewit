# 0248. `combined_fields`, and conditions in `minimum_should_match`

Status: accepted. Spec §5. Next to ADR 0011 (BM25) and the `cross_fields` of `multi_match`.

## Context

`combined_fields` searches several `text` fields as if their texts were one. `cross_fields` has the same aim, but takes the best field for each word, so a word in both title and
body counts once. `combined_fields` adds the two up before it scores (BM25F).

While its `minimum_should_match` was compared with OpenSearch's, conditions such as `2<70%` ("up to two words, all; for more, 70 %") turned out to be read as 0 in every query, so that
any one word was enough.

## Decision

- **A clause for each word**, as OpenSearch builds them: `combined_fields::rewrite` makes a `bool` of `CombinedWord`s, so `operator`, `minimum_should_match`, the clause limit, highlighting
  and saved queries work as they do for `match`.
- **`bm25::combined` scores a word** as Lucene's `CombinedFieldQuery`: the frequencies and the lengths of the fields are added up, each times the weight of its field, and the sum of
  the lengths is rounded and encoded as one length. The document frequency is that of the field with the most documents, and the average length comes from the words of all fields.
- **Refused as in OpenSearch:** fields that are not `text`, fields with different search analyzers, a weight below 1, and fields of which only some have `norms`.
- **Synonyms score one by one**, not as one word, and `operator: and` asks for each of them, as in OpenSearch. With synonyms at search time only, `and` therefore finds little there too.
- **`minimum` reads `minimum_should_match`** for all queries, with conditions. `combined_fields` refuses one that is no number; the other queries still take it as 0, which a later major version will change.

## Where Edgewit differs

- An alias finds what its field finds; OpenSearch looks for words under the name of the alias and finds none. A field named together with its alias counts once, with the larger weight.
- Fields of which only some have `norms` are refused by `_validate/query` too; OpenSearch says there that the query is valid, and fails when it runs.

## Checked

The compat tests, recorded on OpenSearch 3.10.1; 1,290 random queries on 24 documents with weights, synonyms, `norms: false`, `similarity: boolean` and `index_options: docs`: the same
documents, scores and text in `_validate/query`. The core tests have 70 of them, and 29 refusals.

## Consequences

- Nothing changes on disk.
- A search with a condition in `minimum_should_match` finds fewer documents than before: those that it asks for.
