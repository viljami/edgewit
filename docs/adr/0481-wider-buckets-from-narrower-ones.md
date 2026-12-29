# 0481: Wider buckets from narrower ones

- Date: 2026-12-29
- Changes: [ADR 0393](0393-rollup-jobs-like-opensearch.md), [ADR 0054](0054-disk-aware-allocation.md)

## Context

A rollup job can read the target of another job. Edgewit let it have any interval. A job of `90m` on hourly summaries put each hour in
the bucket where the hour begins, so half of its buckets held the readings of two hours and the others those of one. Nothing said so.

OpenSearch refuses such a job when it runs, and ends it as `failed`. It refuses more than that: it takes a month for 2,629,746 seconds,
which no number of hours or days divides, so a monthly job cannot read a daily one there. Of 17 pairs measured on 3.10.1 it refused 11.

Edgewit also let `cluster.info.update.interval` be shorter than the 10 seconds that OpenSearch asks for.

## Decision

- **The interval of the job must be longer than that of each job that wrote the source, and an exact multiple of it.** Otherwise the
  run fails with OpenSearch's words: `Target interval [90m] must be an exact multiple of source interval [1h]`.
- **Months, quarters and years may be made of anything that divides a day.** Every month begins with a day, so their sums are right.
  This is the common next step after days, and refusing it would only copy a rounding. It stays a difference.
- **`cluster.info.update.interval` is at least `10s`**, and `_cluster/settings/_describe` says so.

## Consequences

- Breaking: a job whose interval is that of its source, or does not fit it, fails at its next run and is disabled. What it wrote stays.
- OpenSearch compares with the first job of a source only. Edgewit compares with all, since the summaries of all are read.
- Time zones are not compared, as in OpenSearch: days that begin in Helsinki do not fill days in UTC.
