---
title: Scripts
description: Change a document where it is with a few lines of Painless, in updates, copies and ingest pipelines. How to write, try out and store a script in Edgewit, and where its limits are.
---

A script changes a document on the server. The client sends `ctx._source.count++` instead of reading the document, adding one, and writing it
back before somebody else does. Scripts are in Painless, the language of OpenSearch (35.1.0). It looks like Java, with `def` for a value of any type.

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

`GET /_scripts/painless/_context?context=update` lists the classes that a script may use, with their methods.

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

- 10 seconds, since other writes to the shard wait for an update,
- 64 MB for all the values it makes,
- 1,000,000 rounds of loops in one function, and calls 500 deep,
- 10,000,000 values and 200 MB of texts in the document that it leaves.

One that goes further ends with an error, and its document stays as it was.

## What is different from OpenSearch

- Scripts run in updates, copies and [ingest pipelines](../ingestion/#scripts-and-conditions). In queries, sorts and aggregations they are refused with a 400.
- `java.time`, `BigDecimal`, `BigInteger` and `java.text` are not there. A script that names one is refused.
- Two clients that update one document never conflict. OpenSearch answers a 409 to one of them unless `retry_on_conflict` is set.
- There is no limit on how many scripts are read in 5 minutes.

[ADR 0486](https://github.com/viljami/edgewit/blob/main/docs/adr/0486-scripts-in-painless.md) lists the smaller differences.
