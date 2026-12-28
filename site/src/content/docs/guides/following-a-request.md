---
title: Following a request
description: Give a request a name, find it in the answer, the tasks and the log, and log requests without a restart.
---

An application says that a search failed at 14:02. Two headers and one setting show what it sent and what came back.

## Name your requests

| Header | Who sets it | What it is for |
|---|---|---|
| `X-Opaque-Id` | the application | Which program or user asked, such as `shop-search`. Many requests may have the same |
| `X-Request-Id` | mostly a proxy | This one request, such as a UUID (30.0.0) |

```bash
curl -i 'localhost:9200/shop/_search?q=mug' -H 'X-Opaque-Id: shop-search' -H 'X-Request-Id: 7f3a9c'
# x-opaque-id: shop-search
# x-request-id: 7f3a9c
```

- **Both come back** in the headers of the answer, also when it is an error.
- **Tasks have them.** `GET /_tasks?detailed` shows them in `headers`, on every node that works for the request.
- **The [slow log](../configuration/#find-slow-searches-and-writes) and the [list of expensive searches](../slow-searches/#find-the-searches-that-cost-most)**
  have the `X-Opaque-Id`.
- **One value each.** Two different ones are a 400, and so is an `X-Request-Id` that is empty or longer than 128 characters. `http.request_id.max_length` takes
  16 to 1024.

## Log each request

Turn on a line for each request and one for its answer (30.0.0):

```bash
curl -X PUT localhost:9200/_cluster/settings -H 'content-type: application/json' -d '{
  "transient": {
    "logger.org.opensearch.http.HttpTracer": "trace",
    "http.tracer.include": ["/shop/*"],
    "http.tracer.exclude": ["*/_bulk*"]
  }
}'
```

```text
TRACE edgewit::logging::requests: [41][shop-search][7f3a9c][GET][/shop/_search?q=mug] received request from [10.0.0.7:51422]
TRACE edgewit::logging::requests: [41][shop-search][7f3a9c][NOT_FOUND][404][application/json; charset=UTF-8][353] sent response to [10.0.0.7:51422] after [2ms]
```

`[41]` is the number of the request on this node, `[353]` the length of the answer in bytes. Without `include` every path is logged. A pattern counts for the
path with its parameters, so end it with `*`.

The log then has what people search for in `?q=`. It has no bodies and no other headers, so no passwords. Turn it off when you are done:

```bash
curl -X PUT localhost:9200/_cluster/settings -H 'content-type: application/json' -d '{
  "transient": { "logger.*": null, "http.tracer.*": null }
}'
```

## Change the level while the server runs

`logger.<name>` takes `off`, `error`, `warn`, `info`, `debug` or `trace`, for all nodes at once (30.0.0). `null` goes back to
[`log.level`](../configuration/) of each node.

| Name | What it is for |
|---|---|
| `logger._root` | Everything, libraries included |
| `logger.org.opensearch`, `logger.edgewit` | Edgewit's own lines |
| `logger.edgewit.insights` | One module. The log names it as `edgewit::insights` |
| `logger.org.opensearch.http.HttpTracer` | The requests, as above |

Another name is a 400, so a mistake shows at once.
