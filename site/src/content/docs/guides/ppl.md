---
title: PPL commands
description: The commands of OpenSearch's Piped Processing Language that Edgewit runs, with what each does to the rows. Read fields out of log lines, chart them over time, add totals, take lists apart, join two indices.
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
| `source=access GET ms>100` | [Finds the documents with these words and values](#search-for-words) (35.0.0) |
| `where ms > 100` | Keeps the rows for which the condition is true. The [functions](../ppl-functions/) include SQL's, and the [search of texts](../sql/#search-the-text) are SQL's |
| `fields a, b*`, `fields - a` | Keeps or drops columns; `*` stands for any part of a name (25.11.0). `table` is the same command (25.11.0) |
| `rename a as b, x_* as y_*` | Gives columns another name, with `*` many at once (25.11.0) |
| `eval kb = bytes / 1024` | Computes columns |
| `sort - a, b`, `sort 5 a desc` | Orders the rows and keeps the first 5 (25.11.0). `num(a)`, `str(a)` and `ip(a)` compare texts as numbers, numbers as texts, and addresses (25.11.0) |
| `reverse` | Turns the last order around (25.11.0) |
| `head 5 from 10` | Keeps 5 rows after the first 10 |
| `stats avg(ms) by host` | [One row for each group](../sql/#groups) |
| `eventstats avg(ms) by host` | Every row, with the values of its group beside it (25.11.0) |
| `streamstats sum(ms) by host` | Every row, with the values of its group [up to this row](#count-up-to-each-row) (26.0.0) |
| `trendline sma(3, ms)` | The average of each row and those before it (25.11.0) |
| `dedup 2 host` | Keeps the first 2 rows of each value |
| `top 3 host`, `rare host` | The most or least common values |
| `timechart`, `chart` | [Groups by time or by a field, split by another](#chart-groups-over-time) (26.0.0) |
| `bin ms span=100` | [The range each number is in](#put-numbers-into-ranges) (26.0.0) |
| `parse`, `grok`, `rex` | [New columns out of a text](#read-fields-out-of-a-text) (25.11.0) |
| `regex line = '^GET'` | Keeps the rows whose text has a match, with `!=` those without (25.11.0) |
| `replace 'a' with 'b' in line` | Changes texts (25.11.0) |
| `fillnull with 0 in ms` | Puts a value where there is none (25.11.0) |
| `addtotals`, `addcoltotals` | [The sum of each row or column](#add-totals) (25.11.0) |
| `flatten o` | Makes a column of each field of an object (25.11.0) |
| `expand`, `mvexpand`, `mvcombine`, `nomv` | [Lists to rows, and rows to lists](#take-lists-apart) (26.0.0) |
| `transpose 5` | Turns 5 rows into columns (25.11.0) |
| `convert num(size)` | [Numbers, sizes, durations and times out of texts](#turn-texts-into-numbers) (26.1.0) |
| `fieldformat ms = tostring(ms, "commas")." ms"` | An `eval` that may have a text before or after its value (26.1.0) |
| `spath input=doc` | [The values of a JSON text](#take-json-texts-apart) (26.1.0) |
| `foreach a* [eval …]` | [The same for several fields or values](#do-the-same-for-several-fields) (26.1.0) |
| `xyseries day host in ("a", "b") n` | [A column for each value of a field](#make-a-wide-table) (26.1.0) |
| `timewrap 1d` | [A day beside the day before](#compare-a-day-with-the-one-before) (26.1.0) |
| `makeresults count=3` | Starts a query with rows of its own, also from CSV or JSON in `data` (26.1.0) |
| `explain source=access GET` | Shows the search that a query would run, as `_plugins/_ppl/_explain` does (35.0.0) |
| `source=prom.pump_pressure` | [A metric of a Prometheus server](../prometheus-in-ppl/) (39.0.0) |
| `rest '/_cluster/health' \| spath input=response path=status` | Starts a query with the health of the cluster, as JSON in `response` (35.0.0) |
| `describe access` | Starts a query with the fields of an index and their types (26.1.0) |
| `patterns line` | [What log lines have in common](#find-what-log-lines-have-in-common) (26.1.0) |
| `ad time_field='t'`, `kmeans centroids=3`, `ml action='train' …` | [Unusual rows, groups of rows, and models](../learn-from-rows/#learn-inside-a-query) (34.1.0) |
| `graphlookup staff start=boss edge=boss-->name as chain` | [Documents that lead on to others](#follow-documents-that-name-one-another) (26.1.0) |
| `join`, `lookup` | [Rows of another index beside these](#join-two-indices) (25.11.0) |
| `where host in [source=hosts]` | [Another search in a condition or a value](#ask-another-index-in-a-condition) (28.1.0) |
| `append`, `union`, `multisearch`, `appendpipe` | [More rows below](#put-rows-below-each-other) (25.11.0) |
| `appendcol [stats count() as all]` | The columns of another search on the same index, row by row beside these (25.11.0) |

## Search for words

What you write beside `source=` is searched for, before the first `|`:

```
source=logs error "payment service" status>=500 earliest=-1h
```

This finds the documents of the last hour that have `error` in some field, `payment service` as a phrase, and a `status` of 500 or more.

| Term | Finds |
|---|---|
| `error` | the word in any field |
| `"payment service"` | the words side by side |
| `pay*`, `host="web-?"` | words that start so; `?` in quotes is one letter of a `keyword` field |
| `status=500`, `status!=500`, `ms>=100` | values of one field; `!=` leaves out documents without the field |
| `level in (error, warn)` | one of several values |
| `not debug`, `a or b`, `a and b`, `a b` | `not` binds first, then `or`, then `and`; words side by side need all |
| `earliest=-1d@d latest=now` | `@timestamp` from the start of yesterday until now |

- `a or b and c` is `(a or b) and c`, unlike in `where`. Use brackets when you mix them.
- Times are `now`, steps such as `-15m`, `-7d` or `+1h`, `@d` for the start of the day, `@w1` for Monday, seconds since 1970, or a date in quotes.
- Quote what has spaces or brackets, and the words `and`, `or`, `not`, `xor`, `in`, `is` and `null`.
- Functions, calculations, `like`, `between` and `is null` belong in `| where`.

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

## Chart groups over time

`timechart` counts by steps of time, and `by` splits each step:

```
source=access | timechart timefield=day span=1mon count() by host
```

| `day` | `host` | `count()` |
|---|---|---|
| 2026-12-01 | a | 3 |
| 2026-12-01 | b | 2 |

- Without `timefield` it reads `@timestamp`, without `span` it takes a minute.
- `per_second(bytes)`, `per_minute`, `per_hour` and `per_day` give the sum of a step as a rate.
- `chart avg(ms) over host by status` does the same for any two fields.
- `by` keeps the 10 values with the greatest sums. The others are together under `OTHER`, and those without a value under `NULL`. `limit=5`,
  `limit=bottom5`, `useother=false`, `otherstr='rest'` and, in `chart`, `usenull` and `nullstr` change that.

## Put numbers into ranges

```
source=access | bin ms span=200 | chart count() over ms by host
```

| `ms` | `host` | `count()` |
|---|---|---|
| 0-200 | a | 1 |
| 0-200 | b | 1 |
| 200-400 | b | 1 |
| 400-600 | a | 1 |

In place of a width, `bins=20` asks for 20 ranges at most, and `span=log10` for powers of ten. A date takes `span=1h`; `bin day span=1d as d` keeps `day` beside
the new column.

## Count up to each row

```
source=access | sort day | streamstats sum(ms) as so_far by host | fields day, host, ms, so_far
```

| `day` | `host` | `ms` | `so_far` |
|---|---|---|---|
| 2026-12-21 | a | 20 | 20 |
| 2026-12-22 | b | 310 | 310 |
| 2026-12-23 | a | | 20 |
| 2026-12-24 | a | 420 | 440 |
| 2026-12-25 | b | 35 | 345 |

`window=5` counts the last 5 rows only, `current=false` leaves the row itself out, and `reset_after=(ms > 400)` starts anew. `earliest(line)` and `latest(line)` take the
value with the first and the last `@timestamp`, `latest(line, day)` that of another field; `stats` has them too.

## Take lists apart

The index `orders` has `tags` with one or more words, and `items`, which is [`nested`](../mappings/):

| `id` | `tags` | `items` |
|---|---|---|
| 1 | `["new", "gift"]` | `[{"sku": "shoe", "price": 80}, {"sku": "hat", "price": 20}]` |
| 2 | `new` | `[{"sku": "hat", "price": 20}]` |

`expand` makes a row of each object:

```
source=orders | expand items as item | fields id, item.sku, item.price
```

| `id` | `item.sku` | `item.price` |
|---|---|---|
| 1 | shoe | 80 |
| 1 | hat | 20 |
| 2 | hat | 20 |

- Give the objects a name of their own. After `expand items`, `items.sku` is still that of the document's first item, as in OpenSearch.
- `mvexpand items limit=1` takes the first of each list, and leaves a field that is no list as it is.
- `mvcombine host` goes the other way: rows that differ in `host` alone become one, with a list. `nomv host` turns that list into one text with a line for each
  value.
- `top tags` counts every tag. Other commands compute with the first value of a field that has several.

## Turn texts into numbers

`makeresults` brings its own rows, which is handy to try a command:

```
makeresults format=csv data='host,size,asked
a,3m,1798329600
b,512k,1798333200' | convert memk(size) as kb, ctime(asked)
```

| `host` | `size` | `asked` | `kb` |
|---|---|---|---|
| a | 3m | 12/27/2026 00:00:00 | 3072 |
| b | 512k | 12/27/2026 01:00:00 | 512 |

| Function | From | To |
|---|---|---|
| `num`, `auto` | `1,200`, `5 ms` | the number |
| `rmcomma`, `rmunit` | `1,200`, `5ms` | `1200`, `5` |
| `memk` | `512k`, `3m`, `2g` | kilobytes |
| `dur2sec`, `mstime` | `01:02:03`, `02:03.5` | seconds |
| `ctime`, `mktime` | seconds, a time as text | the other one, by `timeformat="%Y-%m-%d"` |

Without `as`, the value takes the place of the text. A text that cannot be read gives `null`.

## Take JSON texts apart

`spath` reads a field that holds JSON as text. With a path it takes one value: `spath input=payload path=user.name output=name`. Without one it takes all:

```
source=calls | spath input=payload output=p | fields id, p.user.name, p.ok
```

## Do the same for several fields

`foreach` runs an `eval` for each field that a pattern finds, whose name takes the place of `<<FIELD>>`:

```
source=access | stats avg(ms) as avg_ms, max(ms) as max_ms by host
              | foreach *_ms [eval <<FIELD>> = round(<<FIELD>> / 1000.0, 2)]
```

| `host` | `avg_ms` | `max_ms` |
|---|---|---|
| a | 0.22 | 0.42 |
| b | 0.17 | 0.31 |

## Make a wide table

`xyseries` gives each value that you name a column of its own:

```
source=access | stats max(ms) as slowest by day, host | xyseries day host in ("a", "b") slowest
```

| `day` | `a` | `b` |
|---|---|---|
| 2026-12-21 | 20 | |
| 2026-12-22 | | 310 |
| 2026-12-23 | | |
| 2026-12-24 | 420 | |
| 2026-12-25 | | 35 |

## Compare a day with the one before

`timewrap` puts the periods of a `timechart` over one another:

```
source=visits | where @timestamp >= '2026-12-25 00:00:00' and @timestamp < '2026-12-28 00:00:00'
              | timechart span=6h count() as hits | timewrap 1d
```

| `@timestamp` | `hits_2days_before` | `hits_1day_before` | `hits_latest_day` |
|---|---|---|---|
| 2026-12-27 00:00 | 1 | | 6 |
| 2026-12-27 06:00 | 2 | 4 | |
| 2026-12-27 12:00 | 3 | | 7 |

- The days are counted back from the end in `where`. Without one, or with `align=now`, from now.
- `timewrap 1w`, `1mon`, `1q` and `1y` work too. `series=short` names the columns `hits_s0`, `hits_s1` and so on.

## Find what log lines have in common

`patterns` gives each line its pattern, or with `mode=aggregation` counts the lines of each. `method=brain` compares the lines with one another:

```
source=app-logs | patterns line method=brain mode=aggregation variable_count_threshold=3
```

| `patterns_field` | `pattern_count` | `sample_logs` |
|---|---|---|
| `user <*> signed in from <*IP*>` | 3 | `user ann signed in from 10.0.0.7`, … |
| `GET /cart took <*> ms` | 1 | `GET /cart took 1204 ms` |

- **`variable_count_threshold`** is how many words must stand in one place before it becomes `<*>`: 5 unless you say so. Lower it for few lines.
- **`method=simple_pattern`**, the default, looks at one line at a time. `patterns line pattern='[0-9]+'` turns `disk sda1 is 91% full` into
  `disk sda<*> is <*>% full`.
- **`patterns line by host`** compares the lines of each host apart. `by` comes right after the field.
- **`show_numbered_token=true`** names the places `<token1>`, `<token2>` and shows in `tokens` what stood there.
- **`max_sample_count=3`** keeps three lines of each pattern, `new_field='p'` names the column.

## Follow documents that name one another

`graphlookup` starts from a value, finds the documents that have it, and goes on from what these name. Here from a person to the boss, and to the
boss's boss:

```
graphlookup staff start="Dev" edge=boss-->name maxDepth=5 depthField=step as chain
  | expand chain | fields chain.step, chain.name, chain.boss
```

| `chain.step` | `chain.name` | `chain.boss` |
|---|---|---|
| 0 | Dev | Eliot |
| 1 | Eliot | Ron |
| 2 | Ron | Andrew |
| 3 | Andrew | |

- **After a source**, `source=trips | graphlookup staff start=traveller edge=boss-->name as chain` gives each row a list in `chain`.
- **`maxDepth`** is how many steps follow the first: 0 unless you say so.
- **`edge=boss<->name`** goes both ways. `filter=(pay > 20)` leaves documents out. `batchMode=true` starts from all rows together.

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
- `right join` keeps all rows of the second index, `full join` those of both, `cross join` takes any condition. They are a 400 until
  [`plugins.calcite.all_join_types.allowed`](../sql/#limits-and-defaults) is `true` (28.0.0).

`lookup` adds chosen columns and keeps every row:

```
source=access | lookup hosts host replace team as owner | stats count() as hits by owner | sort hits
```

| `hits` | `owner` |
|---|---|
| 2 | |
| 3 | shop |

With `append` for `replace`, a column that is there already is only filled where it has no value.

## Ask another index in a condition

A search in brackets can stand in `where` and `eval` (28.1.0). `in` looks a value up among its rows:

```
source=access | where host in [source=hosts | where team = 'shop' | fields host] | fields host, ms
```

| `host` | `ms` |
|---|---|
| a | 20 |
| a | |
| a | 420 |

- `not in` keeps the others, `(host, team) in […]` compares two values. A search with a `null` among its values leaves `not in` without a row: put
  `where isnotnull(host)` in it.
- `exists [source=hosts | where hosts.host = access.host]` asks whether there is a row at all. Here the search names a field of the row around it,
  `access.host`. `source=access as a` makes it `a.host`.

A search with one row and one column is a value:

```
source=access | where ms > [source=access | stats avg(ms)] | fields host, ms
source=hosts | eval hits = [source=access | where access.host = hosts.host | stats count()] | fields host, hits
```

| `host` | `hits` |
|---|---|
| a | 3 |
| c | 0 |

An `=` between the two indices makes the search fast: they meet as in a join. `in` looks among all rows of its search, or among the first
[`plugins.ppl.subsearch.maxout`](../sql/#limits-and-defaults).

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

A user needs the right to read every index that the query names. The answer ends at 10,000 rows, or at [`plugins.query.size_limit`](../sql/#limits-and-defaults). The rows in between are held in memory, up to
[`indices.breaker.request.limit`](../sql/#groups): keep the second index of a join the smaller one, and choose its fields with
`[source=b | fields host, team]`.

Where answers differ from OpenSearch's is in the decision records on [rows](https://github.com/viljami/edgewit/blob/main/docs/adr/0408-ppl-commands-on-rows.md),
[charts and lists](https://github.com/viljami/edgewit/blob/main/docs/adr/0414-ppl-charts-and-lists.md),
[rows and values](https://github.com/viljami/edgewit/blob/main/docs/adr/0416-ppl-commands-that-make-rows-and-values.md),
[patterns and graphs](https://github.com/viljami/edgewit/blob/main/docs/adr/0417-ppl-patterns-and-graphlookup.md),
[several searches](https://github.com/viljami/edgewit/blob/main/docs/adr/0409-ppl-commands-that-read-several-searches.md),
[searches in brackets](https://github.com/viljami/edgewit/blob/main/docs/adr/0447-ppl-searches-in-brackets.md) and
[search terms](https://github.com/viljami/edgewit/blob/main/docs/adr/0485-search-terms-in-ppl.md), and on the [compatibility page](../../reference/compatibility/).
