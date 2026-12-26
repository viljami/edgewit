---
title: Measuring a ranking
description: Rate a few results by hand, and let _rank_eval tell with one number whether a changed query ranks better. A worked example in Edgewit, from 0.55 to 0.96.
---

You raise the weight of the title, and one search looks better. What of the others? `_rank_eval` (since 19.3.0) runs a list
of searches, compares their hits with the ratings that you gave, and answers with one number for all.

## Rate what people look for

Six notes from a boiler room:

| Note | Title | Text |
|---|---|---|
| 1 | Pump 4 lost pressure | The valve closed too early. Restarted at noon. |
| 2 | Valve replaced | Replaced the valve of pump 4. Pressure is back, pump runs. |
| 3 | Pressure alarm in the boiler room | The alarm rang twice. No pressure was lost at the pump. |
| 4 | Boiler serviced | Yearly service of the boiler. All valves were checked. |
| 5 | Order list | A new pump, two pressure gauges, filters. |
| 6 | Alarm tested | The alarm of the boiler room rings again. |

Someone who searches for "pump pressure" wants note 1 first, then 2. Note 3 helps a little, and the order list not at all.
That makes the ratings 3, 2, 1 and 0. For "boiler alarm", note 3 is worth 3, note 6 is 2 and note 4 is 0.

## Measure

```sh
curl 'localhost:9200/notes/_rank_eval' -H 'Content-Type: application/json' -d '{
  "templates": [{
    "id": "search",
    "template": { "source": { "query": { "multi_match": { "query": "{{words}}", "fields": ["text"] } } } }
  }],
  "requests": [
    {
      "id": "pump pressure", "template_id": "search", "params": { "words": "pump pressure" },
      "ratings": [
        { "_index": "notes", "_id": "1", "rating": 3 },
        { "_index": "notes", "_id": "2", "rating": 2 },
        { "_index": "notes", "_id": "3", "rating": 1 },
        { "_index": "notes", "_id": "5", "rating": 0 }
      ]
    },
    {
      "id": "boiler alarm", "template_id": "search", "params": { "words": "boiler alarm" },
      "ratings": [
        { "_index": "notes", "_id": "3", "rating": 3 },
        { "_index": "notes", "_id": "6", "rating": 2 },
        { "_index": "notes", "_id": "4", "rating": 0 }
      ]
    }
  ],
  "metric": { "dcg": { "normalize": true, "k": 5 } }
}'
```

The answer has the mean as `metric_score`, and under `details` each search with its hits and their ratings. Change `fields`,
send it again, and compare:

| `fields` | "pump pressure" finds | "boiler alarm" finds | `metric_score` |
|---|---|---|---|
| `text` | 2, 5, 3 | 6, 4, 3 | 0.55 |
| `title`, `text` | 1, 2, 5, 3 | 6, 3, 4 | 0.91 |
| `title^3`, `text` | 1, 3, 2, 5 | 3, 4, 6 | 0.96 |

A 1 would be the order of the ratings. The title brings note 1 in, and its weight puts note 3 first for "boiler alarm". It also
puts note 3 before note 2 for "pump pressure", which the mean hides and `details` shows.

A search that needs no template stands in its request as `request`, with the body of a `_search`.

## Choose a metric

| `metric` | Tells | Parameters |
|---|---|---|
| `precision` | Which share of the hits is relevant | `relevant_rating_threshold` (1), `ignore_unlabeled` (`false`), `k` (10) |
| `recall` | Which share of the relevant documents was found | `relevant_rating_threshold`, `k` |
| `mean_reciprocal_rank` | How high the first relevant hit stands: 1 for the first place, 0.5 for the second | `relevant_rating_threshold`, `k` |
| `dcg` | How much is gained by reading from the top; `normalize` compares it with the best order, up to 1 | `normalize` (`false`), `unknown_doc_rating`, `k` |
| `expected_reciprocal_rank` | How soon a reader who stops at a good hit stops | `maximum_relevance` (required), `unknown_doc_rating`, `k` |

`k` is how many hits of each search count, and replaces its `size`. A document is relevant when its rating reaches
`relevant_rating_threshold`.

## Find what is not rated yet

A better query finds documents that nobody has rated. They are listed as `unrated_docs`, and count as not relevant for
`precision` unless `ignore_unlabeled` is `true`. To rate them, show what they say with `"summary_fields": ["title"]` in the request.

A search that fails has its error under `failures`, and the mean is that of the others.

## Who may do it

The user needs `indices:data/read/rank_eval` on the indices, and what a [`_msearch`](../users-and-roles/) needs. The searches find
what the user may see, so two users can get two scores.

## More searches than you can rate

[Search experiments](../search-experiments/) take the searches from what people type and the ratings from what they click (23.3.0).
