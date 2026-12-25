---
title: Rank by parts of words
description: How prefix, wildcard, regexp and fuzzy queries score what they find, with the rewrite methods.
---

A `prefix` query scores every document 1, because it only filters:

```bash
curl -X POST 'localhost:9200/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {"_index": "shop", "_id": "1"}}
{"title": "Lamp for a desk"}
{"index": {"_index": "shop", "_id": "2"}}
{"title": "Lamp and lampshade"}
{"index": {"_index": "shop", "_id": "3"}}
{"title": "Lampposts of London"}
{"index": {"_index": "shop", "_id": "4"}}
{"title": "Lamp"}
'
```

`rewrite` ranks by the words that the prefix stands for (18.0.0):

```json
POST /shop/_search
{"query": {"prefix": {"title": {"value": "lamp", "rewrite": "scoring_boolean"}}}}
```

| Title | Default | `scoring_boolean` |
|---|---|---|
| Lamp and lampshade | 1.0 | 0.68 |
| Lampposts of London | 1.0 | 0.53 |
| Lamp | 1.0 | 0.22 |
| Lamp for a desk | 1.0 | 0.14 |

`lamp`, `lampshade` and `lampposts` each score as in a `match`: two words count more than one, a rare word more than a common one, and a short title more than a long one.

## The methods

| `rewrite` | Words used | Score of a word |
|---|---|---|
| `constant_score` (default of `prefix`, `wildcard`, `regexp`) | all | none: a document scores the `boost` |
| `constant_score_blended` | all | as `constant_score` |
| `constant_score_boolean` | all, 1024 at most | as `constant_score` |
| `scoring_boolean` | all, 1024 at most | as in a `match` |
| `top_terms_N` | the best `N` | as in a `match` |
| `top_terms_boost_N` | the best `N` | its boost |
| `top_terms_blended_freqs_N` (default of `fuzzy`, with `N` from `max_expansions`) | the best `N` | as in a `match`, each as common as the most common of them |

The best words of a `fuzzy` query are the nearest ones. The words of a pattern are equally good, so `top_terms_N` keeps the first `N` of the alphabet, **and the documents that only have others are not found**.

`all, 1024 at most` means that a query with more words is a 400, `maxClauseCount is set to 1024`. The setting `indices.query.bool.max_clause_count` raises the limit.

## Where it goes

| Query | Parameter |
|---|---|
| `prefix`, `wildcard`, `regexp`, `fuzzy` | `rewrite` |
| `match`, `multi_match`, `match_bool_prefix` with `fuzziness` | `fuzzy_rewrite` |
| `query_string` | `rewrite` for `lam*`, `fuzzy_rewrite` for `lamo~` |

`wildcard`, `constant_keyword` and `keyword` fields with `index: false` score a constant with every method.

For a search box, [`search_as_you_type`](../search-as-you-type/) finds the start of the last word without listing words. A method other than `constant_score` reads the list of words on each search, which takes longer
the more words begin with the prefix.
