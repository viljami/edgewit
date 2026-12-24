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

- `?format=csv` and `?format=raw` answer with plain text.
- `fetch_size` in the body pages the rows behind a `cursor`: send `{"cursor": "…"}` to the same address for the next page.
- `GROUP BY` and `HAVING` work with `count`, `sum`, `avg`, `min` and `max`: `SELECT host, avg(bytes) FROM requests GROUP BY host`.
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

A column of `SELECT` and a value of `eval` may be an expression of these:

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

## Mistakes answer with a reason

A function given the wrong thing says what it takes:

```
year function expected {[DATE],[TIMESTAMP],[STRING]}, but got [INTEGER]
```

An empty value makes an empty result, a division by zero too.

## What does not work yet

- Functions in `WHERE`, `GROUP BY`, `HAVING` and `ORDER BY`, or beside a `GROUP BY`; in PPL, in `where` and `stats`.
- `JOIN`, subqueries, and the functions of full-text search (`match`, `query_string`). A [search](../../reference/compatibility/) does
  the last.
- Statements without `fetch_size` return up to 10,000 rows.

With security on, a user needs `cluster:admin/opensearch/ql/sql/query` for SQL, `cluster:admin/opensearch/ppl` for PPL, and the right to
search the index. Hidden documents and fields stay hidden. The [ADR](https://github.com/viljami/edgewit/blob/main/docs/adr/0236-expressions-in-sql-and-ppl.md)
lists where answers differ from OpenSearch's.
