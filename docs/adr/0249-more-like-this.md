# 0249. `more_like_this`: every shard chooses the words

Status: accepted. Spec §5. Next to ADR 0199 (shapes from documents) and ADR 0227 (`_termvectors`).

## Context

`more_like_this` finds documents like some texts, like documents of an index, or like documents in the request. It chooses the words that are often in what is liked and rare in the
index, and searches for those. OpenSearch asks `_termvectors` for the words of the documents and chooses on each shard, by the documents of that shard.

## Decision

- **The server reads the documents before the search runs**, as it does for `indexed_shape` and `percolate`: `indexed_shapes::liked` asks `_termvectors` for each, on whatever node
  it is and with the caller's rights, and puts the words into the request. A document that is missing, has another `version` or may not be read adds no words, as in OpenSearch.
- **An item without `_index`** is in the index that is searched. When a search runs on several, an `ids` search tells which of them have the document, and each index gets the words of its own.
- **A document that is only in the request** and names no index is split into words by each shard, with the analyzers of its index.
- **`more_like_this::rewrite` makes a `bool`** of the chosen words on each shard; scores, limits and explanations are then those of ordinary queries. The words are ranked by their count times
  Lucene's `ClassicSimilarity.idf`. Many words tell equally much, and `max_query_terms` (25) keeps some of them: `choose` walks through them in the order of a Java `HashMap` and with Lucene's
  heap, so the same ones are kept.
- **The liked documents are left out** by a `must_not` on their ids, unless `include` is `true`.
- **A word in a `keyword` or `match_only_text` field** scores here by how rare it is, as in OpenSearch, although a `term` query scores a constant there.
- **Quirks kept:** a text is split as the first of the `fields`, and each word goes to the field that has it in most documents; a document in the request likes all its fields unless it names some;
  `unlike` documents count only beside `like` documents; `null` is as if a parameter was not there.

## Where Edgewit differs

- Nothing is marked by `highlight`. OpenSearch's `unified` highlighter marks nothing either; its `plain` one marks words when `min_doc_freq` is 1 or less.
- A document without `_index` in a search of several indices is found once it is refreshed; OpenSearch also reads it before.
- `_validate/query` with `rewrite=true` does not show the chosen words, and `_explain` shows the words of `keyword` fields without the steps of their score.
- Documents of an index work in `_search`, `_msearch`, `_count`, `_explain`, `_validate/query`, `_delete_by_query` and `_update_by_query`, and are a 400 in a query that is saved or run elsewhere.
  Texts work everywhere.
- The `routing` of a liked document is no word of it. OpenSearch counts it when `fields` is left out, so that with a low `minimum_should_match` every document with the same `routing` matches.
- How rare a word is goes by the number of documents; OpenSearch's counts their `nested` objects too. That can move `boost_terms` scores and the choice between words that tell almost equally much.
  In a shard of more than 10,000 documents, the words for a query inside `nested` are chosen by documents, not by objects.
- With `dfs_query_then_fetch`, words of `keyword` fields score by their own shard.

## Checked

The compat tests, recorded on OpenSearch 3.10.1, and 1,450 random queries on 60 documents: the same documents and scores. The core tests have 70 more of them.

## Consequences

- Nothing changes on disk.
- Reading the liked documents costs one request each before the search, two on several indices.
