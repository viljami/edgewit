---
title: PPL commands
description: The 31 commands of OpenSearch's Piped Processing Language that Edgewit runs, with what each does to the rows. Read fields out of log lines, compare a row with its group, add totals, join two indices.
---

A PPL query starts with `source=` and an index. Each `|` hands the rows to the next command:

```sh
curl 'localhost:9200/_plugins/_ppl' -H 'Content-Type: application/json' -d '{
  "query": "source=access | where ms > 100 | sort - ms | fields host, line, ms | head 5"
}'
```

The examples below read five requests:

| `day` | `host` | `line` | `ms` |
|---|---|---|---|
| 2026-12-21 | a | `GET /shop/shoes 200` | 20 |
| 2026-12-22 | b | `GET /shop/hats 500` | 310 |
| 2026-12-23 | a | `POST /cart 200` | |
| 2026-12-24 | a | `GET /shop/hats 500` | 420 |
| 2026-12-25 | b | `-` | 35 |

## All commands

| Command | What it does |
|---|---|
| `where ms > 100` | Keeps the rows for which the condition is true. The [functions](../sql/#functions) and the [search of texts](../sql/#search-the-text) are SQL's |
| `fields a, b*`, `fields - a` | Keeps or drops columns; `*` stands for any part of a name (25.11.0). `table` is the same command (25.11.0) |
| `rename a as b, x_* as y_*` | Gives columns another name, with `*` many at once (25.11.0) |
| `eval kb = bytes / 1024` | Computes columns |
| `sort - a, b`, `sort 5 a desc` | Orders the rows and keeps the first 5 (25.11.0). `num(a)`, `str(a)` and `ip(a)` compare texts as numbers, numbers as texts, and addresses (25.11.0) |
| `reverse` | Turns the last order around (25.11.0) |
| `head 5 from 10` | Keeps 5 rows after the first 10 |
| `stats avg(ms) by host` | [One row for each group](../sql/#groups) |
| `eventstats avg(ms) by host` | Every row, with the values of its group beside it (25.11.0) |
| `trendline sma(3, ms)` | The average of each row and those before it (25.11.0) |
| `dedup 2 host` | Keeps the first 2 rows of each value |
| `top 3 host`, `rare host` | The most or least common values |
| `parse`, `grok`, `rex` | [New columns out of a text](#read-fields-out-of-a-text) (25.11.0) |
| `regex line = '^GET'` | Keeps the rows whose text has a match, with `!=` those without (25.11.0) |
| `replace 'a' with 'b' in line` | Changes texts (25.11.0) |
| `fillnull with 0 in ms` | Puts a value where there is none (25.11.0) |
| `addtotals`, `addcoltotals` | [The sum of each row or column](#add-totals) (25.11.0) |
| `flatten o` | Makes a column of each field of an object (25.11.0) |
| `transpose 5` | Turns 5 rows into columns (25.11.0) |
| `join`, `lookup` | [Rows of another index beside these](#join-two-indices) (25.11.0) |
| `append`, `union`, `multisearch`, `appendpipe` | [More rows below](#put-rows-below-each-other) (25.11.0) |
| `appendcol [stats count() as all]` | The columns of another search on the same index, row by row beside these (25.11.0) |

## Read fields out of a text

`parse` takes a Java expression that matches the whole text. Each named group is a column:

```
source=access | parse line '(?<verb>\w+) (?<path>\S+) (?<status>\d+)' | fields verb, path, status
```

| `verb` | `path` | `status` |
|---|---|---|
| GET | /shop/shoes | 200 |
| GET | /shop/hats | 500 |
| POST | /cart | 200 |
| GET | /shop/hats | 500 |
| | | |

The last line does not match, so its columns are empty texts. In JSON, write each `\` twice.

`grok` has names for 72 common expressions. The new columns work in every command after it:

```
source=access | grok line '%{WORD:verb} %{URIPATH:path} %{INT:status}'
              | where status = '500' | stats count() as errors, avg(ms) as ms by path
```

This answers one row: 2 errors in `/shop/hats`, 365 ms on average.

`rex` looks for a match anywhere in the text. A row without one has `null`:

- `rex field=line '(?<status>\d+)$'` reads the number at the end.
- `rex field=line '(?<part>[a-z]+)' max_match=3` lists up to 3 matches, `max_match=0` up to 10.
- `rex field=line mode=sed 's/\d+$/***/'` changes the text, as `sed` does.

Such a query reads each document. A `where` before them, on a field of the index, narrows the search. If you ask often, read the fields
[when they are written](../ingestion/).

## Compare a row with its group

`stats` gives one row for each host. `eventstats` keeps every row:

```
source=access | fields host, ms | eventstats avg(ms) as usual by host | eval above = ms - usual | sort host, ms
```

| `host` | `ms` | `usual` | `above` |
|---|---|---|---|
| a | | 220 | |
| a | 20 | 220 | -200 |
| a | 420 | 220 | 200 |
| b | 35 | 172.5 | -137.5 |
| b | 310 | 172.5 | 137.5 |

`trendline sort day sma(2, ms) as smooth` compares each day with the one before. `wma` counts the newer days for more. Rows without a value go.

## Add totals

```
source=access | stats count() as hits by host | addcoltotals labelfield='host' label='all'
```

| `hits` | `host` |
|---|---|
| 3 | a |
| 2 | b |
| 5 | all |

`addtotals` adds a column `Total` with the sum of each row's numbers. `addtotals col=true` does both.

## Join two indices

The index `hosts` knows who runs which host:

| `host` | `team` |
|---|---|
| a | shop |
| c | search |

`join` names what has to be equal, then the index:

```
source=access | where ms > 100 | left join left=l right=r on l.host = r.host hosts | fields l.host, ms, team
```

| `host` | `ms` | `team` |
|---|---|---|
| b | 310 | |
| a | 420 | shop |

- `join` alone keeps the rows that meet one, `left join` all rows, `semi join` the rows that meet one without its columns, `anti join` those that meet
  none.
- `join host hosts` is shorter where the field has the same name in both. Of other fields with one name, it shows the second index's.
- With `on`, such a field of the second index is `r.host`.
- In place of an index, `[source=hosts | where team = 'shop']` joins the rows of a query.
- `max=1` takes the first match only.

`lookup` adds chosen columns and keeps every row:

```
source=access | lookup hosts host replace team as owner | stats count() as hits by owner | sort hits
```

| `hits` | `owner` |
|---|---|
| 2 | |
| 3 | shop |

With `append` for `replace`, a column that is there already is only filled where it has no value.

## Put rows below each other

```
source=access | stats count() as hits by host | append [source=access | where ms > 100 | stats count() as slow]
```

| `hits` | `host` | `slow` |
|---|---|---|
| 3 | a | |
| 2 | b | |
| | | 2 |

Columns with the same name become one, so they must have the same type. `union` turns them into a type that holds both:
`source=access | union old_access, [source=archive | head 100]`. `| multisearch [source=a] [source=b]` starts a query with the rows of both, the
newest `@timestamp` first. `appendpipe [stats sum(hits) as hits]` puts what the commands make of the rows below them.

A user needs the right to read every index that the query names. The answer ends at 10,000 rows. The rows in between are held in memory, up to
[`indices.breaker.request.limit`](../sql/#groups): keep the second index of a join the smaller one, and choose its fields with
`[source=b | fields host, team]`.

## What does not work yet

`bin`, `chart`, `timechart`,
`streamstats`, `patterns`, `spath`, `expand` and `mvexpand`. `right`, `full` and `cross` joins, which OpenSearch refuses until a setting allows them. Search terms after `source=`. In `eventstats`: `earliest`, `latest` and `row_number`.

Where answers differ from OpenSearch's is in the decision records on [rows](https://github.com/viljami/edgewit/blob/main/docs/adr/0408-ppl-commands-on-rows.md) and
[several searches](https://github.com/viljami/edgewit/blob/main/docs/adr/0409-ppl-commands-that-read-several-searches.md) and on the [compatibility page](../../reference/compatibility/).
