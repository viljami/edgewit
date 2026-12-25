---
title: The newest and the nearest first
description: Rank search hits by how recent or how near they are, with distance_feature.
---

Two events match "jazz". One is tonight, around the corner. The other is next year, two countries away. `distance_feature` (17.1.0) adds to the score of what is near a date or a place:

```bash
curl -X PUT 'localhost:9200/events' -H 'content-type: application/json' -d '{
  "mappings": {"properties": {"title": {"type": "text"}, "starts": {"type": "date"}, "venue": {"type": "geo_point"}}}
}'
curl -X POST 'localhost:9200/events/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {"_id": "1"}}
{"title": "Jazz in the park", "starts": "2027-06-01T19:00:00Z", "venue": "60.17,24.94"}
{"index": {"_id": "2"}}
{"title": "Jazz in the harbour", "starts": "2027-06-08T19:00:00Z", "venue": "60.16,24.96"}
{"index": {"_id": "3"}}
{"title": "Jazz in the mountains", "starts": "2027-06-01T19:00:00Z", "venue": "46.95,7.45"}
'
```

```json
POST /events/_search
{"query": {"bool": {
  "must": {"match": {"title": "jazz"}},
  "should": [
    {"distance_feature": {"field": "starts", "origin": "2027-06-01T18:00:00Z", "pivot": "7d"}},
    {"distance_feature": {"field": "venue", "origin": [24.94, 60.17], "pivot": "10km"}}
  ]
}}}
```

The hits are `1`, `2`, `3`: the event in the park gains almost 2, the one a week later about 1.4, and the one in the mountains 1.

| Parameter | |
|---|---|
| `field` | a `date`, `date_nanos` or `geo_point` |
| `origin` | the best value: a date, also `now-1h`, or a place |
| `pivot` | the distance at which the score is half: `7d`, `12h`, `500m`, `10km` |
| `boost` | the score at the origin; 1 without it |

The score is `boost * pivot / (pivot + distance)`. It falls on both sides of the origin, so next week and last week count alike. A document with several values counts by its nearest, and one
without a value is not found, which is why the query stands in `should` here.

Write a date to the second. `"origin": "2027"` means the end of 2027, as in OpenSearch.

## Or a decay

`function_score` has [`gauss`, `exp` and `linear`](../../blog/the-nearest-good-coffee/), which can multiply the score, leave a zone around the origin untouched (`offset`) and reach almost 0 far
away. `distance_feature` only adds, and needs no choice of a curve.
