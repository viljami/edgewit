---
title: Scripts
description: Change documents, and find, score and sort them, with a few lines of Painless. How to write, try out and store a script in Edgewit, and where its limits are.
---

A script changes a document on the server. The client sends `ctx._source.count++` instead of reading the document, adding one, and writing it
back before somebody else does. Scripts are in Painless, the language of OpenSearch (35.1.0), or are plain [formulas](#formulas). Painless looks like Java, with `def` for a value of any type.

## Change one document

```sh
curl -X PUT 'localhost:9200/pages/_doc/home?refresh=true' -H 'Content-Type: application/json' -d '{"views": 41, "tags": ["new"]}'

curl -X POST 'localhost:9200/pages/_update/home' -H 'Content-Type: application/json' -d '{
  "script": {
    "source": "ctx._source.views += params.by; if (ctx._source.views > 40) { ctx._source.tags.add(params.tag) }",
    "params": { "by": 1, "tag": "popular" }
  }
}'
```

The document is now `{"tags": ["new", "popular"], "views": 42}`. Other writes to it wait until the script is done, so ten clients that each add one
make ten: `retry_on_conflict` is not needed.

`ctx` is the document with what is known of it:

| | |
|---|---|
| `ctx._source` | The document, to read and to change. `ctx._source.remove('tags')` takes a field away |
| `ctx.op` | What becomes of it: `index` writes it, `none` leaves it as it was, `delete` deletes it |
| `ctx._index`, `ctx._id`, `ctx._routing`, `ctx._version` | Where it is, and how often it was written |
| `ctx._now` | The time, in milliseconds since 1970 |

Send what changes from one request to the next in `params`. A script is then read once and kept, and a text from a user can never become code.

### When there is no document yet

`upsert` is the document to start with. With `scripted_upsert` the script runs on that one too:

```sh
curl -X POST 'localhost:9200/pages/_update/about' -H 'Content-Type: application/json' -d '{
  "script": "ctx._source.views++",
  "upsert": { "views": 0, "tags": [] },
  "scripted_upsert": true
}'
```

The updates of a `_bulk` take the same bodies.

## Change many documents

`_update_by_query` runs a script on every document that a query finds:

```sh
curl -X POST 'localhost:9200/pages/_update_by_query?refresh=true' -H 'Content-Type: application/json' -d '{
  "query": { "range": { "views": { "lt": 10 } } },
  "script": "ctx._source.tags.removeIf(tag -> tag == \"popular\"); ctx._source.quiet = true"
}'
```

The answer counts `updated`, `deleted` and `noops`. A script that fails ends the request. The batches of 1,000 documents before it stay
written, so write a script that can run twice.

## Change what is copied

In a `_reindex`, a script may also send a document somewhere else:

```sh
curl -X POST 'localhost:9200/_reindex?refresh=true' -H 'Content-Type: application/json' -d '{
  "source": { "index": "pages" },
  "dest": { "index": "pages-2" },
  "script": {
    "source": "if (ctx._source.remove(\"quiet\") == true) { ctx._index = \"pages-quiet\" } ctx._source.seen = ctx._source.remove(\"views\")"
  }
}'
```

The field `views` is called `seen` in the copies, and quiet pages go to an index of their own. The user needs the permission to write there too.
`ctx._id = null` gives a copy a new id, and `ctx.op = 'noop'` leaves a document out.

## Change what comes in

In an ingest pipeline, a `script` processor changes each document before it is written, and `if` says when a processor runs:

```json
{ "set": { "field": "level", "value": "error", "if": "ctx.status >= 500" } }
```

[Scripts and conditions](../ingestion/#scripts-and-conditions) has an example to run.

## Search with a script

A search reads a document with `doc['field']`, which has the field's values from the index, as sorts and aggregations use them. Four shops to search:

```sh
curl -X POST 'localhost:9200/shops/_bulk?refresh=true' -H 'Content-Type: application/x-ndjson' -d '
{"index":{"_id":"1"}}
{"name":"Harbour books","rating":4.5,"votes":12,"opened":"2019-05-04"}
{"index":{"_id":"2"}}
{"name":"Old books","rating":5.0,"votes":1,"opened":"2023-11-20"}
{"index":{"_id":"3"}}
{"name":"Books and coffee","rating":4.1,"votes":310,"opened":"2012-01-09"}
{"index":{"_id":"4"}}
{"name":"Corner books"}
'
```

### Score

One vote of five stars says less than 310 votes of four. `script_score` puts that into the order:

```sh
curl 'localhost:9200/shops/_search?filter_path=hits.hits._id,hits.hits._score' -H 'Content-Type: application/json' -d '{
  "query": {"script_score": {
    "query": {"bool": {"must": {"match": {"name": "books"}}, "filter": {"exists": {"field": "votes"}}}},
    "script": {
      "source": "doc[\"rating\"].value * saturation(doc[\"votes\"].value, params.half)",
      "params": {"half": 10}
    }
  }}
}'
```

Shop 3 comes first with 3.97, then 1 with 2.45 and 2 with 0.45. `_score` in a script is what the inner query gave. `saturation`, `sigmoid`, `randomScore` and
the `decay…` functions for numbers, dates and places are there, and `function_score` takes a `script_score` too.

### Choose

The query `script` keeps the documents for which the script gives `true`:

```sh
curl 'localhost:9200/shops/_search?filter_path=hits.hits._id' -H 'Content-Type: application/json' -d '{
  "query": {"bool": {"filter": [
    {"exists": {"field": "opened"}},
    {"script": {"script": "doc[\"opened\"].value.getDayOfWeekEnum() == DayOfWeek.MONDAY"}}
  ]}}
}'
```

It finds the shops 2 and 3. The script runs last, on what the other clauses leave. That also keeps it fast: a script takes 1 to 2 µs for each document, so 0.1 to 0.2 s for 100,000 of them. That is why shop 4, which has no `opened`, does no harm here: `doc["opened"].value`
without a value is an error that ends the search. `doc["opened"].size() == 0` asks first.

### Sort, and show what a script makes

```sh
curl 'localhost:9200/shops/_search?filter_path=hits.hits._id,hits.hits.sort,hits.hits.fields' -H 'Content-Type: application/json' -d '{
  "query": {"exists": {"field": "rating"}},
  "sort": {"_script": {"type": "number", "order": "desc", "script": "Math.round(doc[\"rating\"].value * doc[\"votes\"].value)"}},
  "script_fields": {
    "opened": {"script": "doc[\"opened\"].value.format(DateTimeFormatter.ofPattern(\"d.M.yyyy\"))"},
    "initial": {"script": "params._source.name.substring(0, 1)"}
  }
}'
```

The first hit is `{"_id":"3","fields":{"initial":["B"],"opened":["9.1.2012"]},"sort":[1271.0]}`. `params._source` is the document as it was sent. It is read
from the store, which costs more than `doc`.

`terms_set` takes a `minimum_should_match_script`, and `top_hits` and `inner_hits` take `_script` and `script_fields`.

### Dates

A date in `doc` is a `ZonedDateTime` in UTC. `java.time` is there: `plusDays(1)`, `ChronoUnit.DAYS.between(a, b)`,
`withZoneSameInstant(ZoneId.of("Europe/Helsinki"))`, `DateTimeFormatter`. Send the present time in `params`: OpenSearch has no clock for scripts.

## Compute over many documents

An aggregation takes a `script` in place of a `field`. This counts the shops by the decade in which they opened:

```sh
curl 'localhost:9200/shops/_search?size=0&filter_path=aggregations' -H 'Content-Type: application/json' -d '{
  "query": {"exists": {"field": "opened"}},
  "aggs": {"decades": {"terms": {"script": "doc[\"opened\"].value.getYear() / 10 * 10 + \"s\""}}}
}'
```

The buckets are `2010s` with 2 shops and `2020s` with 1. Beside a `field`, the script runs for each value, which it calls `_value`:
`{"max": {"field": "rating", "script": "_value * 20"}}`. `value_type` says what a script gives when it is a `date`, an `ip` or a `boolean`.

### A result of your own

`scripted_metric` builds a result that no other aggregation has. This one weighs each rating by its votes, and names the shop with the most:

```sh
curl 'localhost:9200/shops/_search?size=0&filter_path=aggregations' -H 'Content-Type: application/json' -d '{
  "query": {"exists": {"field": "votes"}},
  "aggs": {"shops": {"scripted_metric": {
    "init_script": "state.votes = 0L; state.stars = 0.0; state.most = 0L; state.name = null",
    "map_script": "long votes = doc[\"votes\"].value; state.votes += votes; state.stars += votes * doc[\"rating\"].value; if (votes > state.most) { state.most = votes; state.name = params._source.name }",
    "combine_script": "return state",
    "reduce_script": "long votes = 0; double stars = 0; def best = null; for (s in states) { votes += s.votes; stars += s.stars; if (best == null || s.most > best.most) { best = s } } return [\"rating\": stars / votes, \"most_votes\": best.name]"
  }}}
}'
```

The value is `{"rating":4.117646967294416,"most_votes":"Books and coffee"}`. `init_script` starts a `state` on each shard, `map_script` adds one document, `combine_script`
gives what travels to the node that answers, and `reduce_script` makes one result of those of all shards. Inside of `terms`, every bucket has a state of its own.

### Compute over buckets

`bucket_script` adds a number to each bucket, `bucket_selector` keeps some, and `moving_fn` looks at a window of them. They see the paths of
`buckets_path` in `params`:

```sh
curl 'localhost:9200/shops/_search?size=0&filter_path=aggregations' -H 'Content-Type: application/json' -d '{
  "aggs": {"stars": {
    "histogram": {"field": "rating", "interval": 1},
    "aggs": {
      "votes": {"sum": {"field": "votes"}},
      "each": {"bucket_script": {"buckets_path": {"votes": "votes", "shops": "_count"}, "script": "Math.round(params.votes / params.shops)"}}
    }
  }}
}'
```

The bucket of 4 stars has 322 votes in 2 shops, so `each` is 161.

## Fields that a script gives

A `derived` field is computed when a search asks for it, so it needs no reindex. This one is the weekday on which a shop opened:

```sh
curl -X PUT 'localhost:9200/shops/_mapping' -H 'Content-Type: application/json' -d '{
  "derived": {
    "weekday": {
      "type": "keyword",
      "script": "if (doc[\"opened\"].size() > 0) emit(doc[\"opened\"].value.getDayOfWeekEnum().toString())"
    }
  }
}'
curl 'localhost:9200/shops/_search?filter_path=hits.hits._id,hits.hits.fields,aggregations' -H 'Content-Type: application/json' -d '{
  "query": {"term": {"weekday": "MONDAY"}},
  "fields": ["weekday"],
  "aggs": {"days": {"terms": {"field": "weekday"}}}
}'
```

It finds the shops 2 and 3, each with `"weekday":["MONDAY"]`. The script gives a value with `emit`, as often as it likes, and a document for which it gives none has
no value. The type is one of `boolean`, `date`, `double`, `float`, `geo_point`, `ip`, `keyword`, `long`, `object` and `text`. A `geo_point` takes `emit(lat, lon)`.

Queries, aggregations, `fields` and `highlight` read such fields. `sort`, `docvalue_fields` and other scripts do not.

A search can bring its own, before you put one into the mapping:

```sh
curl 'localhost:9200/shops/_search?filter_path=hits.hits._id' -H 'Content-Type: application/json' -d '{
  "derived": {"stars": {"type": "double", "script": "if (doc[\"votes\"].size() > 0) emit(doc[\"rating\"].value * doc[\"votes\"].value)"}},
  "query": {"range": {"stars": {"gte": 1000}}}
}'
```

An `object` emits JSON. A query then reads `client.name` from a field `client`, and `properties` says the types of what is inside.

The script runs for each document that the other clauses of the query leave, so give the query a clause that reads the index. For a `text` field, `prefilter_field` names an
indexed field with the same words: the script then runs only where that field matches. `search.derived_field.enabled` switches these fields off for all indices,
`index.query.derived_field.enabled` for one.

## Choose words and places

A script can decide on the words of a text (36.3.0). *US* and *us* are one word to an analyzer that has `lowercase`. This one leaves
words of two capitals alone:

```sh
curl -X PUT localhost:9200/news -H 'Content-Type: application/json' -d '{
  "settings": {"analysis": {
    "filter": {"lowercase_words": {
      "type": "condition",
      "filter": ["lowercase"],
      "script": {"source": "token.term.length() != 2 || Character.isLowerCase(token.term.charAt(1))"}
    }},
    "analyzer": {"default": {"tokenizer": "standard", "filter": ["lowercase_words"]}}
  }}
}'
curl 'localhost:9200/news/_analyze?filter_path=tokens.token' -H 'Content-Type: application/json' -d '{"text": "The US tells us"}'
```

```json
{"tokens":[{"token":"the"},{"token":"US"},{"token":"tells"},{"token":"us"}]}
```

`condition` hands the words that the script takes to other filters, and `predicate_token_filter` keeps them and drops the rest. The script
reads `term`, `position`, `positionIncrement`, `positionLength`, `startOffset`, `endOffset`, `type` and `keyword` of `token`. A document with a
text whose script fails is refused with a 400.

In an [`intervals`](../words-near-each-other/) query, a `script` filter looks at the `start`, `end` and `gaps` of a place. This rule finds "rain" among the
first ten words:

```json
{"match": {"query": "rain", "filter": {"script": {"source": "interval.start < 10"}}}}
```

A script can also [weigh the words](../mappings/#a-formula-in-painless) of a field.

## Change a search before it runs

In a [search pipeline](../search-pipelines/#let-a-script-decide), a script reads and sets options of a search, such as its `size` (37.0.0).

For a model that [learned to rank](../learning-to-rank/#a-feature-that-is-a-script), a script can be one of the features (37.0.0).

## Decide when a monitor warns

The condition of a [monitor](../alerting/#conditions-and-messages) is a script too: it reads what the monitor found as `ctx.results`, and returns whether to
warn. The context is `trigger`, and `aggregation_selector` for the monitors that look at buckets (37.0.0).

## Try a script out

`_execute` runs a script on `params` and shows what it gives:

```sh
curl -X POST 'localhost:9200/_scripts/painless/_execute' -H 'Content-Type: application/json' -d '{
  "script": {
    "source": "params.words.stream().filter(w -> w.length() > 3).map(String::toUpperCase).collect(Collectors.joining(\", \"))",
    "params": { "words": ["a", "script", "in", "one", "line"] }
  }
}'
```

```json
{"result":"SCRIPT, LINE"}
```

An error points at its place:

```json
"script_stack": [
  "ctx._source.author.name = 'Ann'",
  "                  ^---- HERE"
],
"caused_by": {
  "type": "null_pointer_exception",
  "reason": "Cannot invoke \"Object.getClass()\" because \"callArgs[0]\" is null"
}
```

Here `author` is missing. `ctx._source.author?.name` reads without an error, and `if (ctx._source.author == null)` tells first.

To try a script of a search, name its `context`, `filter` or `score`, an index and a document. The document is not written:

```sh
curl -X POST 'localhost:9200/_scripts/painless/_execute' -H 'Content-Type: application/json' -d '{
  "script": {"source": "doc[\"rating\"].value * saturation(doc[\"votes\"].value, 10)"},
  "context": "score",
  "context_setup": {"index": "shops", "document": {"rating": 4, "votes": 10}}
}'
```

```json
{"result":2.0}
```

`GET /_scripts/painless/_context?context=update` lists the classes that a script may use, with their methods.

## Formulas

Where a script gives a number, it can also be a formula in the language `expression` (37.0.0):

```sh
curl 'localhost:9200/shops/_search?filter_path=hits.hits._id,hits.hits.fields' -H 'Content-Type: application/json' -d '{
  "query": {"match_all": {}},
  "script_fields": {"weight": {"script": {
    "lang": "expression",
    "source": "doc[\"rating\"].value * ln(1 + doc[\"votes\"].value) * factor",
    "params": {"factor": 2}
  }}}
}'
```

It has numbers, the operators of JavaScript, functions such as `min`, `pow`, `sqrt`, `ln` and `haversin`, params by their bare names, `_score`, and the fields
of the document. A field with several values has `min()`, `max()`, `avg()`, `median()`, `sum()` and `count()`, a date has `.date.year` and the like, a place `.lat` and `.lon`. A
document without a value counts as 0, where Painless ends the search.

Filters, scores, script fields, sorts by number, `terms_set` and aggregations take formulas.

## Store a script

```sh
curl -X PUT 'localhost:9200/_scripts/count-view/update' -H 'Content-Type: application/json' -d '{
  "script": { "lang": "painless", "source": "ctx._source.views += params.by" }
}'

curl -X POST 'localhost:9200/pages/_update/home' -H 'Content-Type: application/json' -d '{
  "script": { "id": "count-view", "params": { "by": 1 } }
}'
```

With `/update` after the name, Edgewit reads the script for updates and refuses one with an error. Every node of a cluster has it.

## Limits

A script sees its values and nothing else: no files, no network, no other documents. Each run may take

- 10 seconds, since other writes to the shard wait for an update; the runs for the words of one text have them together. A search has its `timeout` besides, and can be cancelled between two documents,
- 64 MB for all the values it makes,
- 1,000,000 rounds of loops in one function, and calls 500 deep,
- 10,000,000 values and 200 MB of texts in the document that it leaves.

One that goes further ends with an error, and its document stays as it was.

A search script never runs on a document that the user's role hides, and finds no field that it hides. A user whose role masks fields gets a 403 for
scripts in searches and aggregations.

## What is different from OpenSearch

- A similarity takes no stored script.
- `BigDecimal`, `PriorityQueue`, `StringJoiner`, `java.text` and a few classes of `java.time`, such as `YearMonth`, are not there. A script that names one
  is refused.
- A regular expression cannot have `\X` or the name of a letter, as in `\N{DASH}`.
- Hexadecimal numbers that end in `d` or `f`, such as `0x1F`, can be read. OpenSearch fails on them.
- Two clients that update one document never conflict. OpenSearch answers a 409 to one of them unless `retry_on_conflict` is set.
- There is no limit on how many scripts are read in 5 minutes.
- A `derived` field cannot have a dot in its name. OpenSearch 3.10.1 hangs on one.
- `fuzzy`, `exists` and `match_phrase_prefix` find the values of a `derived` field. OpenSearch finds nothing.

[ADR 0486](https://github.com/viljami/edgewit/blob/main/docs/adr/0486-scripts-in-painless.md),
[ADR 0488](https://github.com/viljami/edgewit/blob/main/docs/adr/0488-scripts-in-searches.md),
[ADR 0489](https://github.com/viljami/edgewit/blob/main/docs/adr/0489-scripts-in-aggregations.md) and
[ADR 0503](https://github.com/viljami/edgewit/blob/main/docs/adr/0503-fields-that-scripts-give.md) list the smaller differences.
