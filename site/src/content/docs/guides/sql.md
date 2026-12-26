---
title: SQL and PPL
description: Ask an index in SQL or in OpenSearch's Piped Processing Language, and compute values with 137 functions, CASE and CAST. What the two languages take in Edgewit, with examples.
---

The same documents answer a search, a SQL statement and a line of PPL. Clients written for OpenSearch's SQL plugin, such as Dashboards'
Query Workbench, send them to the same addresses and get the same answers.

## Ask in SQL

```sh
curl 'localhost:9200/_plugins/_sql' -H 'Content-Type: application/json' -d '{
  "query": "SELECT host, bytes / 1024 AS kb, dayname(ts) FROM requests WHERE status >= 500 ORDER BY ts DESC LIMIT 5"
}'
```

`schema` names each column and its type, `datarows` has the rows:

```json
{
  "schema": [
    { "name": "host", "type": "keyword" },
    { "name": "bytes / 1024", "alias": "kb", "type": "long" },
    { "name": "dayname(ts)", "type": "keyword" }
  ],
  "datarows": [["web-1", 14, "Wednesday"]],
  "total": 1, "size": 1, "status": 200
}
```

- A field in a field, such as the `keyword` of a `text`, is `title.raw`: `SELECT upper(title.raw)`. Until 16.1.1 it was `null`.
- `?format=csv` and `?format=raw` answer with plain text.
- `fetch_size` in the body pages the rows behind a `cursor`: send `{"cursor": "…"}` to the same address for the next page.
- `GROUP BY` counts and sums: `SELECT host, avg(bytes) FROM requests GROUP BY host`. See [Groups](#groups).
- `SHOW TABLES LIKE %` lists the indices, `DESCRIBE TABLES LIKE requests` the fields of one.

## Ask in PPL

PPL reads from left to right. Each `|` hands its rows to the next command:

```sh
curl 'localhost:9200/_plugins/_ppl' -H 'Content-Type: application/json' -d '{
  "query": "source=requests | where status >= 500 | eval kb = bytes / 1024, day = dayname(ts) | fields host, kb, day | sort - kb | head 5"
}'
```

The commands are `where`, `fields`, `eval`, `sort`, `head`, `rename`, `stats … by`, `dedup`, `top` and `rare`.

## Functions

A column of `SELECT`, a condition, a group, an order and a value of `eval` may be an expression of these:

| Kind | Functions |
|---|---|
| Operators | `+ - * / %`, `= <> != < <= > >=`, `AND`, `OR`, `NOT`, `IN`, `BETWEEN`, `LIKE`, `REGEXP`, `IS NULL` |
| Choice | `CASE`, `if`, `ifnull`, `nullif`, `isnull`, `isnotnull`, `coalesce` |
| Types | `CAST(… AS …)`, `typeof` |
| Numbers | `abs`, `ceil`, `floor`, `round`, `truncate`, `rint`, `sign`, `mod`, `pow`, `sqrt`, `cbrt`, `exp`, `expm1`, `ln`, `log`, `log2`, `log10`, `sin`, `cos`, `tan`, `cot`, `asin`, `acos`, `atan`, `atan2`, `sinh`, `cosh`, `degrees`, `radians`, `pi`, `e`, `rand`, `conv`, `crc32`, `add`, `subtract`, `multiply`, `divide` |
| Text | `upper`, `lower`, `trim`, `ltrim`, `rtrim`, `length`, `concat`, `concat_ws`, `substring`, `left`, `right`, `locate`, `position`, `replace`, `reverse`, `ascii`, `strcmp` |
| Parts of a date | `year`, `quarter`, `month`, `week`, `yearweek`, `day`, `dayofweek`, `weekday`, `dayofyear`, `hour`, `minute`, `minute_of_day`, `second`, `microsecond`, `dayname`, `monthname`, `last_day`, `extract` |
| Dates and text | `date_format`, `time_format`, `str_to_date`, `get_format`, `date`, `time`, `timestamp`, `datetime`, `makedate`, `maketime` |
| Between dates | `date_add`, `date_sub`, `adddate`, `subdate`, `addtime`, `subtime`, `timestampadd`, `timestampdiff`, `datediff`, `timediff`, `period_add`, `period_diff`, `convert_tz` |
| Dates and numbers | `unix_timestamp`, `from_unixtime`, `to_days`, `from_days`, `to_seconds`, `sec_to_time`, `time_to_sec` |
| Now | `now`, `sysdate`, `curdate`, `curtime`, `utc_date`, `utc_time`, `utc_timestamp` |

Other names of the same functions work too: `dayofmonth`, `ceiling`, `power`, `substr`. Dates are in UTC; `convert_tz(ts, '+00:00',
'Europe/Helsinki')` shows them elsewhere.

A few that reports use:

```sql
SELECT CASE WHEN status >= 500 THEN 'error' WHEN status >= 400 THEN 'refused' ELSE 'fine' END AS outcome,
       date_format(ts, '%Y-%m-%d %H:00') AS hour,
       timestampdiff(MINUTE, ts, now()) AS minutes_ago,
       CAST(bytes AS double) / 1048576 AS mb
FROM requests
```

A statement without `FROM` computes one row: `SELECT last_day('2024-02-10')` answers `2024-02-29`.

## Conditions and orders

```sql
SELECT e.host, e.status FROM requests e
WHERE e.ts > date_sub(now(), INTERVAL 1 DAY) AND lower(e.host) LIKE 'web%' AND hour(e.ts) BETWEEN 0 AND 5
ORDER BY length(e.host) DESC, 2
```

The first condition compares a field with one value, so the index answers it. The other two are computed on each document that it leaves:
of a year of requests, those of one day. A statement whose only condition is `hour(ts) < 6` reads every document. Put a range on a field
beside it.

- `ts <= '2024-01-31'` ends at midnight, at the start of that day. Write `ts < '2024-02-01'` for all of January.
- `NOT status > 400` finds documents without a `status` in SQL. In PPL it does not.
- An order may name a column by its alias or its place: `ORDER BY 2`. Missing values come first, with `DESC` last; `NULLS FIRST` and
  `NULLS LAST` choose.
- `SELECT DISTINCT host, status` answers each pair once.

## Groups

```sql
SELECT date_format(ts, '%Y-%m') AS month,
       count(*) AS requests,
       100.0 * count(*) FILTER(WHERE status >= 500) / count(*) AS failed_percent,
       percentile(bytes, 95) AS large
FROM requests
WHERE ts >= '2024-01-01'
GROUP BY month
HAVING requests > 100
ORDER BY failed_percent DESC
```

A group, an aggregate and a `HAVING` may be expressions, and an aggregate may be part of one.

| Aggregates | |
|---|---|
| Both languages | `count`, `sum`, `avg`, `min`, `max`, `var_pop`, `var_samp`, `stddev_pop`, `stddev_samp`, `percentile(field, 95)` |
| SQL | `count(DISTINCT …)`, `variance`, `std`, `stddev`, and `FILTER(WHERE …)` after any of them |
| PPL | `distinct_count` or `dc`, `median`, `first`, `last`, `list`, `values`, `count(eval(status >= 500))` |

In PPL, `span` makes steps of a number or a time: `ms`, `s`, `m`, `h`, `d`, `w`, `M`, `q` or `y`.

```
source=requests | eval kb = bytes / 1024 | stats avg(kb), count() by span(ts, 1h) as hour, host
```

`GROUP BY year(ts)` reads one bucket for each day, not each document. An aggregate of an expression, such as `sum(bytes / 1024)`, reads every
document that the condition leaves; `sum(bytes) / 1024` does not. Groups come sorted by their keys, those without a value first.

Groups are put together in memory, all of them before a `LIMIT` picks some. They count towards `indices.breaker.request.limit`, 60% of the
node's memory for [all searches together](../configuration/#limits-that-protect-a-node). A statement that passes it is a 429 `CircuitBreakingException`, and the node goes on
(from 21.1.0). Group by fewer fields, or put a condition before the groups.

## Mistakes answer with a reason

A function given the wrong thing says what it takes:

```
year function expected {[DATE],[TIMESTAMP],[STRING]}, but got [INTEGER]
```

An empty value makes an empty result, a division by zero too.

## What does not work yet

- `JOIN`, subqueries, window functions (`OVER`), and the functions of full-text search (`match`, `query_string`). A [search](../../reference/compatibility/) does
  the last.
- Statements without `fetch_size` return up to 10,000 rows. Groups have no such limit but memory. A statement whose condition or order is computed ignores `fetch_size` and returns
  its rows at once.

With security on, a user needs `cluster:admin/opensearch/ql/sql/query` for SQL, `cluster:admin/opensearch/ppl` for PPL, and the right to
search the index. Hidden documents and fields stay hidden. Three decision records list where answers differ from OpenSearch's: for
[functions](https://github.com/viljami/edgewit/blob/main/docs/adr/0236-expressions-in-sql-and-ppl.md),
[conditions and orders](https://github.com/viljami/edgewit/blob/main/docs/adr/0238-expressions-in-conditions-and-orders.md) and
[groups](https://github.com/viljami/edgewit/blob/main/docs/adr/0239-expressions-in-groups-and-aggregates.md).
