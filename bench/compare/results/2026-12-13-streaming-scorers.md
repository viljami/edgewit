# Streaming bool and text scorers, early hit rejection

Same setup as the [baseline](2026-12-13-baseline.md): 2,708,746 http_logs documents, 2 CPUs and 2 GiB per server,
one client, p50 of 50 runs. OpenSearch's numbers are the baseline's (`request_cache=false`).

Changes measured here:

- `bool` walks its clauses' scorers side by side (leapfrogging the required ones) instead of building a sorted map
  per clause.
- `match` and `dis_max` sum each document's clause scores from one sorted vector instead of a sorted map.
- The hit collector drops a document that sorts after the last hit it keeps, comparing the first sort key before
  reading the others, and stops scoring when no hit is kept (`size: 0`).

| search | before ms | after ms | speedup | opensearch ms | opensearch faster |
|---|---:|---:|---:|---:|---:|
| match-all | 105.7 | 80.9 | 1.3× | 1.8 | 46× |
| term | 1.8 | 1.7 | 1.0× | 1.8 | 1× |
| multi-term-filter | 287.1 | 77.7 | 3.7× | 2.4 | 32× |
| range | 117.8 | 108.4 | 1.1× | 2.0 | 55× |
| 200s-in-range | 735.4 | 256.0 | 2.9× | 3.1 | 82× |
| 400s-in-range | 235.7 | 138.6 | 1.7× | 2.0 | 69× |
| hourly-agg | 222.7 | 232.2 | 1.0× | 3.1 | 75× |
| hourly-agg-with-filter-and-metrics | 617.0 | 638.7 | 1.0× | 101.9 | 6× |
| status-terms-agg | 209.7 | 222.3 | 0.9× | 42.2 | 5× |
| desc-sort-size | 303.4 | 111.8 | 2.7× | 2.3 | 49× |
| asc-sort-size | 303.0 | 145.0 | 2.1× | 1.9 | 76× |
| range-size | 100.0 | 112.8 | 0.9× | 2.1 | 52× |
| desc-sort-timestamp | 288.5 | 175.0 | 1.6× | 17.4 | 10× |
| asc-sort-timestamp | 193.7 | 113.3 | 1.7× | 11.0 | 10× |
| match-request | 759.8 | 430.6 | 1.8× | 2.0 | 215× |
| match-request-and | 395.5 | 137.3 | 2.9× | 11.9 | 12× |
| match-phrase-request | 260.9 | 216.4 | 1.2× | 33.2 | 7× |
| multi-match-request | 128.1 | 75.4 | 1.7× | 2.4 | 32× |
| prefix-request | 7.4 | 7.2 | 1.0× | 2.0 | 4× |
| wildcard-request-raw | 329.8 | 315.5 | 1.0× | 7.8 | 41× |
| match-with-sort | 826.2 | 531.0 | 1.6× | 16.6 | 32× |

Aggregations are unchanged (they still visit every match). The next step is to stop counting at
`track_total_hits` (10,000 by default) and skip documents that cannot enter the top hits, as Lucene does.
