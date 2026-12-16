# One index against monthly indices

Run on 2026-12-16 for #141, before Ruuvi Home Lite moves from monthly indices to one index with
`index.data.retention`. Edgewit `2.0.0-alpha.51` (release build, run directly, not in Docker) on a 4-core Intel Xeon
cloud container at 2.1 GHz, with the default `writer_memory_mb`. The benchmark client ran on the same machine.

5256000 readings in each layout: 10 sensors, one reading per 60 s, 365 days from 2025-01-01. 5 warm-up and 20 measured runs per search, one client; latencies are p50 / p90 in ms.
Loading both layouts (each reading twice) took 373.9 s.

| search | hits | one index | monthly, `layout-m-*` | monthly, only the months touched |
|---|---:|---:|---:|---:|
| count, last day | 14400 | 1.6 / 2.2 | 2.0 / 2.2 | 0.6 / 0.9 (1) |
| per-sensor 5m averages, last day | 14400 | 30.4 / 37.3 | 31.5 / 36.8 | 28.9 / 32.8 (1) |
| count, last week | 100800 | 2.1 / 2.4 | 2.6 / 3.5 | 1.5 / 3.7 (1) |
| per-sensor 1h averages, last week | 100800 | 28.4 / 35.7 | 32.6 / 37.0 | 27.8 / 34.9 (1) |
| count, last month | 432000 | 4.7 / 5.3 | 5.1 / 6.2 | 3.7 / 4.9 (1) |
| per-sensor 6h averages, last month | 432000 | 49.1 / 57.5 | 65.6 / 70.9 | 55.4 / 66.7 (1) |
| count, last year | 5256000 | 37.4 / 41.7 | 36.1 / 40.2 | 37.4 / 43.1 (12) |
| per-sensor 1d averages, last year | 5256000 | 541.3 / 650.7 | 508.0 / 563.4 | 475.5 / 562.6 (12) |
| latest reading | 5256000 | 13.1 / 15.0 | 27.6 / 31.5 | 27.6 / 30.0 (12) |

## Reading

- **Windows inside one month** (day, week, month): one index and the one month index take the same time, within a
  few milliseconds. Edgewit skips whole blocks of the timestamp column by min/max, so the older readings in the big
  index cost almost nothing.
- **The whole year:** about equal. The averages search takes about 0.5 s because it aggregates every one of the
  5.26 M readings, whichever layout holds them. This is what rollups (#142) make cheap.
- **Latest reading** (sort by `@timestamp`, `size` 1): one index takes half the time, because twelve indices each
  have to find their own latest reading.
- **Searching `layout-m-*`** costs a little more than naming the months, because every monthly index is opened and
  searched even when the window misses it.

One index with retention is as fast as monthly indices for these searches, and faster for the latest reading. The
measurements give no reason to keep monthly indices.
