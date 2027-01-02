---
title: How a query is read
description: See what an index looks for when a search finds nothing, or the wrong documents.
---

A search that finds nothing seldom says why. `_validate/query` with `explain=true` shows what the index looks for. It
reads no document.

```sh
curl 'localhost:9200/shop/_validate/query?explain=true&filter_path=explanations.explanation' \
  -H 'Content-Type: application/json' -d '{"query": {"match": {"titel": "fox"}}}'
```

```json
{"explanations":[{"explanation":"MatchNoDocsQuery(\"unmapped fields [titel]\")"}]}
```

The index has `title`, not `titel`. The text is Lucene's, and has the same words as in OpenSearch.

## What to look for

With `title` analyzed as English, `price` a `scaled_float` with a factor of 100 and `sold` a `date`:

| Query | Shown as | It says |
|---|---|---|
| `{"match": {"title": "Foxes"}}` | `title:fox` | the word is searched as the analyzer writes it |
| `{"term": {"title": "Foxes"}}` | `title:Foxes` | `term` does not analyze: no document has this word |
| `{"multi_match": {"query": "Quick Foxes", "fields": ["title^2", "body"]}}` | `((body:quick body:foxes) \| (title:quick title:fox)^2.0)` | each field has its own words; the best one counts |
| `{"bool": {"must": {"match": {"title": "foxes"}}, "must_not": {"term": {"state": "sold"}}}}` | `+title:fox -ConstantScore(state:sold)` | `+` must match, `-` must not, `#` filters without a score |
| `{"range": {"price": {"gt": 9.99}}}` | `…price:[1000 TO 9223372036854775807]…` | the first price above 9.99 is 10.00 |
| `{"range": {"sold": {"gte": "2026-01-01", "lt": "2026-02-01"}}}` | `…sold:[1767225600000 TO 1769903999999]…` | dates are milliseconds in UTC, both ends included |

Numbers and dates are shown twice or three times, as `indexQuery`, `dvQuery` and `Approximate`: ways to find the same
documents. The bounds are the part to read.

## A query that is refused

`_validate/query` also says what is wrong with a query, without running it:

```sh
curl 'localhost:9200/shop/_validate/query?explain=true&filter_path=explanations.error' \
  -H 'Content-Type: application/json' -d '{"query": {"range": {"sold": {"gte": "now-1q"}}}}'
```

```json
{"explanations":[{"error":"[shop/pcLD1tlJpNuty1qOqo76Sg] QueryShardException[failed to create query: unit [q] not supported for date math [-1q]]; nested: OpenSearchParseException[unit [q] not supported for date math [-1q]];; OpenSearchParseException[unit [q] not supported for date math [-1q]]"}]}
```

Read it from the end: the last part is the cause. A search with this query is a 400, and `error.root_cause` has the same
reason. The texts are those of OpenSearch 3.10.1 since 19.19.0, so a client or a script that looks for one finds it.

## One document

`_explain` says why a document does not match, or how it got its score:

```sh
curl 'localhost:9200/shop/_explain/1?filter_path=matched,explanation.description' \
  -H 'Content-Type: application/json' -d '{"query": {"match_phrase": {"title": "foxes quick"}}}'
```

```json
{"explanation":{"description":"no matching phrase"},"matched":false}
```

| Description | The document |
|---|---|
| `unmapped fields [titel]` | cannot match: the index has no such field |
| `no matching term` | lacks the word |
| `no matching terms` | lacks a word of the phrase |
| `no matching phrase` | has all the words, but not in this order |
| `Failure to meet condition(s) of required/prohibited clause(s)` | fails a clause of a `bool`, which `details` names |

Since 37.6.0 `details` names every clause of a `bool`, `filter` clauses too. This one asks for foxes that are sold:

```sh
curl 'localhost:9200/shop/_explain/2?filter_path=explanation.details.description' \
  -H 'Content-Type: application/json' -d '{"query": {"bool": {
    "must": [{"match": {"title": "foxes"}}], "filter": [{"term": {"state": "sold"}}]}}}'
```

```json
{"explanation":{"details":[{"description":"weight(title:fox in 0) [PerFieldSimilarity], result of:"},{"description":"no match on required clause (state:sold)"}]}}
```

Dates, numbers, `multi_match` and missing fields are shown this way since 19.2.0. The
[slow searches](../slow-searches/) guide shows what each part of a query takes.
