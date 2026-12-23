# 0188. Buckets as wide as the values ask for

- Status: Accepted
- Date: 2026-12-23

## Context

`auto_date_histogram` takes a number of buckets and finds the interval; `variable_width_histogram` takes a number of
buckets and puts numbers that are close together in one. Both were a 400 in Edgewit. OpenSearch decides both while it
collects, in steps that change the answer: which numbers a shard saw first moves the buckets of the second.

## Decision

- **Follow OpenSearch step by step.** The same documents in the same shards give the same buckets, also where the
  result is approximate. 98 requests and 60 random ones were compared (see Divergences for those that differ).
- **`auto_date_histogram` widens as it collects.** A shard starts with seconds, or `minimum_interval`, and moves to
  the next unit when it has more buckets than `buckets` allows. The coordinating node picks the unit for all shards, and
  then the shortest of its lengths that fits: 1, 5, 10 or 30 seconds or minutes, 1, 3 or 12 hours, 1 or 7 days, 1 or 3
  months, 1, 5, 10, 20, 50 or 100 years.
- **`variable_width_histogram` clusters.** A shard sorts its first `initial_buffer` numbers into 3/4 of `shard_size`
  clusters. A later number joins the nearest cluster, or starts its own when it is far from all. The coordinating node
  joins the nearest clusters until `buckets` remain, and splits the overlap of two neighbours in the middle.
- **Metrics inside are merged with their buckets.** OpenSearch collects them in a second pass over the documents. Edgewit
  has one pass and joins the partial results, so a `sum` or a percentile may differ in its last digits.
- **`time_zone` takes a number of hours**, here and in `date_histogram` and `date_range`, and its error names the class
  that OpenSearch's does.

## Divergences

- With `minimum_interval: year` OpenSearch fails with a 500 (`no_such_element_exception`). Edgewit answers.
- An `auto_date_histogram` inside another, or inside a `variable_width_histogram`, may show longer intervals in
  OpenSearch, which rounds finished buckets a second time.
- When the first numbers of a shard are not sorted, OpenSearch puts sub-aggregations into the wrong buckets of a
  `variable_width_histogram`. In Edgewit the metrics of a bucket are those of its documents.
- `top_hits` inside a `variable_width_histogram` is a 400: a bucket's documents are not those of a range, because a
  shard may put a number into another bucket than its bounds say.
- OpenSearch's request cache takes two requests that differ only in `shard_size` or `initial_buffer` for the same.

## Consequences

- What nodes send each other gets two new kinds of partial results, at the end of the list. Nodes of an older version
  refuse the aggregations before that.
- The median of nine searches over 200,000 documents on one shard, in milliseconds, on the same shared 4-core machine:

  | Aggregation | OpenSearch 3.10.1 | Edgewit |
  |---|---|---|
  | `auto_date_histogram`, 10 buckets | 3 | 25 |
  | 100 buckets | 7 | 33 |
  | 100 buckets in `Europe/Helsinki` | 22 | 62 |
  | 100 buckets with a `sum` | 48 | 39 |
  | `variable_width_histogram`, 10 buckets | 46 | 33 |
  | 100 buckets | 108 | 80 |
  | 10 buckets with a `sum` | 117 | 53 |

- OpenSearch counts dates from its index of points without reading them. Edgewit reads every date, so it is slower until
  a metric inside makes OpenSearch read them too.
