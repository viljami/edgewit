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
- `JOIN` puts the rows of several indices together. See [Joins](#joins).
- `SHOW TABLES LIKE %` lists the indices, `DESCRIBE TABLES LIKE requests` the fields of one.

## Ask in PPL

PPL reads from left to right. Each `|` hands its rows to the next command:

```sh
curl 'localhost:9200/_plugins/_ppl' -H 'Content-Type: application/json' -d '{
  "query": "source=requests | where status >= 500 | eval kb = bytes / 1024, day = dayname(ts) | fields host, kb, day | sort - kb | head 5"
}'
```

[Its commands](../ppl/) filter, order, group and change the rows, read fields out of log lines (25.11.0), add totals (25.11.0) and join indices (25.11.0).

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

PPL has [41 more](../ppl-functions/), of lists, JSON and text (26.0.0).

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

## Search the text

*From 25.11.0.* `LIKE` compares a text as a whole. `match` searches its words, as a search does, with the analyzer of the field:

```sql
SELECT url, _score, highlight(message) FROM requests
WHERE match(message, 'connection refused', operator='and') AND status >= 500
```

| Function | Finds |
|---|---|
| `match(field, 'a b')` | documents with one of the words, or with all of them: `operator='and'` |
| `match_phrase(field, 'a b')` | the words side by side, or up to `slop=2` apart |
| `match_phrase_prefix`, `match_bool_prefix` | the same two, the last word unfinished |
| `multi_match([title^2, body], 'a b')` | words in several fields, a hit in `title` counting twice |
| `simple_query_string([title, body], 'a + b')`, `query_string([title], 'a AND b')` | what the syntax of a search box says |
| `query('title:a AND body:b')` | the same, with the fields in the text (SQL only) |
| `wildcard_query(field, 'a%')` | a pattern with `%` and `_`, or `*` and `?` (SQL only) |

They take the parameters of the queries they are named after, such as `fuzziness='AUTO'`, `boost=2` and `analyzer='english'`. They stand in a
`WHERE`, with `AND`, `OR` and `NOT` beside any other condition, and in the `FILTER(WHERE …)` of an aggregate.

**The best first.** In SQL, order by the score: `ORDER BY _score DESC`. Without that order, `_score` is `NULL`. In a `WHERE` with `AND` every document has
the score 0, in OpenSearch too, so put a full-text condition alone where the order matters. `score(match(title, 'fox'), 2)` doubles a score.

PPL's rows come best first without being asked:

```
source=requests | where match(message, 'refused') | fields url, _score | head 5
```

**What was found.** `highlight(message)` answers the parts of the text with the words marked, `highlight(message, pre_tags='<b>', post_tags='</b>')` with marks of
your own, and `highlight('*')` those of every field.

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

## Joins

*From 22.1.0.* A `JOIN` puts the rows of two indices together, here each request with the team that owns its host:

```sql
SELECT h.team, count(*) AS failed, max(r.ts) AS last
FROM hosts h
JOIN requests r ON r.host = h.name
WHERE r.status >= 500 AND h.region = 'eu'
GROUP BY h.team
ORDER BY failed DESC
```

| Join | Rows without a match |
|---|---|
| `JOIN`, `INNER JOIN` | left out |
| `LEFT JOIN` | those of the tables before it stay, with `NULL` for the other's fields |
| `RIGHT JOIN` | those of the table after it stay |
| `FULL JOIN` | all stay |
| `CROSS JOIN`, or a comma between tables with aliases | there is no condition: every pair |

This finds the hosts that never answered a request:

```sql
SELECT h.name FROM hosts h LEFT JOIN requests r ON r.host = h.name WHERE r.host IS NULL
```

- Join as many tables as you need, an index with itself too. `ON` takes any condition, `WHERE`, `GROUP BY` and `ORDER BY` the fields of all tables.
- A field is `alias.field`. The name alone works where only one of the tables has it; otherwise the answer is a 400 that says the name is ambiguous.
- **Put the smaller table first,** or the one with the narrower condition. Edgewit reads the tables in the order you write them, and asks the
  next index only for the values that it found so far, up to 10,000 of them, where the `ON` is an `=` with a `keyword` or a whole number.
- Without an `=`, every row is compared with every other. A thousand rows on each side are a million pairs.
- The rows are joined in memory and count towards `indices.breaker.request.limit`, as groups do.

OpenSearch 3.10 answers some joins otherwise than SQL says: `RIGHT` and `FULL JOIN` leave out the rows without a match, and a `WHERE`
applies before a `LEFT JOIN`. Edgewit answers them as SQL says.

## Subqueries

*From 22.1.0.* A `SELECT` in parentheses may stand for a table, for a list, for one value, or for whether there is a row.

```sql
-- A table, on its own or in a join. Give it an alias, and name its columns with AS.
SELECT t.host, t.errors, h.team
FROM (SELECT host, count(*) AS errors FROM requests WHERE status >= 500 GROUP BY host) AS t
JOIN hosts h ON h.name = t.host
WHERE t.errors > 100

-- A list: the requests to hosts that nobody has registered.
SELECT host, count(*) FROM requests WHERE host NOT IN (SELECT name FROM hosts) GROUP BY host

-- One value: the requests larger than the average, and by how much.
SELECT url, bytes - (SELECT avg(bytes) FROM requests) AS more
FROM requests
WHERE bytes > (SELECT avg(bytes) FROM requests)

-- Whether there is a row.
SELECT count(*) FROM requests WHERE EXISTS (SELECT * FROM incidents WHERE open = true)
```

- Edgewit answers a subquery first, and once. The statement around it then runs as if you had written the values yourself, so an index can look for them.
- A subquery cannot name a field of the statement around it (`WHERE h.name = requests.host`). That asks a question for each row: use a `JOIN`.
- `IN` takes up to 65,536 different values. A `JOIN` takes more. A `NULL` among them is left out, so that `NOT IN` does what you mean.
- A `SELECT` in the place of a value must have one column and at most one row. No row is `NULL`.
- The rows of a `SELECT` in the `FROM` are not held to 10,000, only to memory.

## Number and add up rows

A group gives one row for many. A window function keeps the rows and gives each a value from the others (26.1.0):

```sql
SELECT host, url, ms,
       RANK() OVER (PARTITION BY host ORDER BY ms DESC) AS place,
       AVG(ms) OVER (PARTITION BY host) AS usual
FROM requests
WHERE status = 200
```

| Function | What each row gets |
|---|---|
| `ROW_NUMBER()` | 1, 2, 3, … |
| `RANK()` | equal rows share a number, and the next one counts them: 1, 2, 2, 4 |
| `DENSE_RANK()` | the same without the gap: 1, 2, 2, 3 |
| `SUM`, `AVG`, `COUNT`, `MIN`, `MAX`, `VARIANCE`, `STDDEV`, … | with an `ORDER BY`, a running value up to this row; without one, the value of the whole part |

`PARTITION BY` starts anew for each value, `ORDER BY` says who comes first, and either can be left out. For the slowest request of each host, put the
statement in a `FROM`:

```sql
SELECT host, url, ms
FROM (SELECT host, url, ms, ROW_NUMBER() OVER (PARTITION BY host ORDER BY ms DESC) AS place FROM requests) AS t
WHERE place = 1
```

- `WHERE`, `GROUP BY` and `HAVING` come first, `ORDER BY` and `LIMIT` last: `COUNT(*) OVER ()` beside a `LIMIT 10` still counts all rows. OpenSearch 3.10.1
  counts 10.
- `RANK() OVER (ORDER BY SUM(bytes) DESC)` ranks groups. OpenSearch refuses it.
- Edgewit reads all rows that the `WHERE` finds before it numbers the first. They count towards the memory limit, so let the `WHERE` leave out what you do
  not need.

## Mistakes answer with a reason

A function given the wrong thing says what it takes:

```
year function expected {[DATE],[TIMESTAMP],[STRING]}, but got [INTEGER]
```

An empty value makes an empty result, a division by zero too.

## See what a statement does

`_explain` shows how Edgewit answers a statement, without running it (25.6.0). Read the tree from the inside out: each operator works on
the rows of the one inside it, and the innermost is the search.

```sh
curl 'localhost:9200/_plugins/_sql/_explain' -H 'Content-Type: application/json' -d '{
  "query": "SELECT host, ms FROM requests WHERE status >= 500 AND round(ms) > 1000 LIMIT 10"
}'
```

| Operator | What it does here |
|---|---|
| `ProjectOperator` | picks the columns `[host, ms]` |
| `LimitOperator` | stops after 10 rows |
| `FilterOperator` | keeps the rows with `>(round(ms), 1000)` |
| `OpenSearchIndexScan` | searches with `{"query":{"range":{"status":{"gte":500}}},"size":1000,…}` |

The search finds `status >= 500` in the index. `round(ms)` is in no index, so Edgewit reads every hit and computes it: 1,000 hits at a time.
`WHERE ms >= 1000.5` asks for the same rows and leaves only the search. Look for a `FilterOperator`, a `SortOperator` or an `AggregationOperator`
right above the search when a statement is slow.

`_plugins/_ppl/_explain` does the same for PPL. A `JOIN`, a subquery, a window function, `SHOW`, `DESCRIBE` and a PPL query with a second search are not explained.

## Count the statements

`GET /_plugins/_sql/stats` answers for the node that you ask (25.6.0):

- `request_total` and `ppl_request_total` count the statements since the node started.
- `request_count` and `ppl_request_count` count those of the last whole minute.
- `failed_request_count_cuserr` counts the statements of that minute that were refused, `failed_request_count_syserr` those that Edgewit failed at. PPL's
  names start with `ppl_`.

## Switch a language off

```sh
curl -X PUT 'localhost:9200/_plugins/_query/settings' -H 'Content-Type: application/json' -d '{
  "persistent": { "plugins.ppl.enabled": false }
}'
```

Every PPL query is a 400 from then on, on each node of the cluster (25.6.0). `plugins.sql.enabled` does the same for SQL, `null` switches the
language on again. The user needs `cluster:admin/settings/update`.

## Limits and defaults

These [cluster settings](../configuration/#cluster-settings) hold for every node (28.0.0). Anyone with `cluster:admin/settings/update` changes them as above.

| Setting | Default | What it does |
|---|---|---|
| `plugins.query.size_limit` | `10000` | The most rows of an answer, groups included. Totals and subqueries read all |
| `plugins.query.field_type_tolerance` | `true` | `false` shows the first of several values, not the list. `nested` fields stay lists |
| `plugins.sql.cursor.keep_alive` | `1m` | How long a cursor waits for the next page |
| `plugins.ppl.query.timeout` | `300s` | How long a statement may take, in SQL too. A longer one ends with a 504, `Query execution timed out after 5m` (33.0.0) |
| `plugins.ppl.join.subsearch_maxout` | `0` | How many rows a PPL join reads of its second search. `0` is all; OpenSearch stops at 50,000 |
| `plugins.ppl.subsearch.maxout` | `0` | Among how many rows of its search PPL's `in [source=…]` looks. `0` is all; OpenSearch stops at 10,000 (28.1.0) |
| `plugins.ppl.values.max.limit` | `0` | The most values of `values()`. `0` is all |
| `plugins.ppl.rex.max_match.limit` | `10` | The most matches of `rex` |
| `plugins.calcite.all_join_types.allowed` | `false` | `true` allows [right, full and cross joins](../ppl/#join-two-indices) in PPL |
| `plugins.ppl.pattern.method`, `.mode` | `SIMPLE_PATTERN`, `LABEL` | What [`patterns`](../ppl/#find-what-log-lines-have-in-common) does where a query does not say; also `BRAIN`, `AGGREGATION` |
| `plugins.ppl.pattern.max.sample.count` | `10` | The examples that it shows of each pattern |
| `plugins.ppl.pattern.buffer.limit` | `100000` | How many lines `brain` compares together, at least 50,000 |
| `plugins.ppl.pattern.show.numbered.token` | `false` | `true` numbers the parts that change: `<token1>` |

A client that needs more rows at once raises the first one:

```sh
curl -X PUT 'localhost:9200/_plugins/_query/settings' -H 'Content-Type: application/json' -d '{
  "persistent": { "plugins.query.size_limit": 50000 }
}'
```

## What does not work yet

- `JOIN … USING`, and frames of a window (`ROWS BETWEEN …`).
- The [other commands of PPL](../ppl/#what-does-not-work-yet).
- Statements without `fetch_size` return up to [`plugins.query.size_limit`](#limits-and-defaults) rows. A statement whose condition or order is computed, and one with a join, a subquery or a window function, ignores `fetch_size` and returns
  its rows at once.

With security on, a user needs the right to search every index that the statement names, and for PPL also `cluster:admin/opensearch/ppl`. Before 33.0.0, SQL
needed `cluster:admin/opensearch/ql/sql/query` too. Hidden documents and fields stay hidden. Five decision records list where answers differ from OpenSearch's: for
[functions](https://github.com/viljami/edgewit/blob/main/docs/adr/0236-expressions-in-sql-and-ppl.md),
[conditions and orders](https://github.com/viljami/edgewit/blob/main/docs/adr/0238-expressions-in-conditions-and-orders.md),
[groups](https://github.com/viljami/edgewit/blob/main/docs/adr/0239-expressions-in-groups-and-aggregates.md),
[joins](https://github.com/viljami/edgewit/blob/main/docs/adr/0331-sql-joins-and-subqueries-in-from.md) and
[subqueries](https://github.com/viljami/edgewit/blob/main/docs/adr/0332-sql-subqueries-in-expressions.md).
