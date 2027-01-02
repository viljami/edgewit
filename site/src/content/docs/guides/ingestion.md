---
title: Streaming data in
description: The _bulk contract for producers that stream data into Edgewit, with every message arriving once.
---

Edgewit takes data through OpenSearch's [`_bulk`](https://docs.opensearch.org/latest/api-reference/document-apis/bulk/)
API. This page is the contract for anything that streams into it: how big a request should be, what an answer means,
when to retry, and how to make a retry harmless. An example sidecar in the repository follows it, for
[NATS JetStream](https://docs.nats.io/nats-concepts/jetstream) and [Apache Iggy](https://iggy.apache.org/).

Is your data in Kafka or Amazon Kinesis? An index can [read a topic](../reading-from-kafka/) or [a stream](../reading-from-kinesis/) itself, without a program between them (35.1.0).

Metrics need none of this: an OpenTelemetry client [sends them straight to Edgewit](../metrics/) (10.0.0).

## The `_bulk` contract

### An acknowledged item is durable

A per-item success (`status` 200 or 201) means the operation is in Edgewit's write-ahead log and the log is fsync'd.
It survives `kill -9` and power loss (see [Durability](../../reference/durability/)). Acknowledge your source, commit
your offset or delete your local buffer only for items that answered a success, never for a request that merely
returned 200: `_bulk` answers 200 when some of its items failed, with `"errors": true`.

### Make every retry harmless: `create` with a stable `_id`

Give each document an `_id` that comes from the data's own position or key, such as a stream name and sequence
number, and send it as a `create` action:

```json
{"create": {"_index": "logs", "_id": "EVENTS:1042"}}
{"service": "api", "latency": 12}
```

Sending the same `create` again answers a per-item 409 `version_conflict_engine_exception` and changes nothing.
Treat that 409 as success: the document is already there. With that rule, any request can be sent again after a
timeout, a dropped connection or a crash, and each document is still written once, with `_version` 1. An `index`
action with a stable `_id` is idempotent too, but a replay overwrites whatever another writer changed since.

Positions restart when a stream or topic is deleted and created again. Write a recreated stream into a new index,
or its new messages are taken for duplicates of the old documents.

### Batch size

Send at most **1000 operations and 4 MiB of documents** per request. Edgewit writes a `_bulk` body in batches of
that size, with one write-ahead-log append and one fsync per index and batch, so a request within one batch is
written in one step. Larger requests work, but if one fails after its first batch, the batches before the failure
stay written (where OpenSearch would refuse all of it). With stable `_id`s and `create`, sending the whole request
again is still safe. The body may not exceed `limits.max_body_bytes` (100 MB by default), nor
`indexing_pressure.memory.limit` (a tenth of the node's memory by default).

Leave `refresh` unset: documents become searchable within the index's `refresh_interval` (1 s by default), and
`?refresh=true` on every request costs a refresh per request.

### One request that stays open

`_bulk/stream` takes operations as they come and answers each batch while the request goes on (25.11.0). A producer with a trickle of
documents needs no buffer of its own, and pays for one connection:

```bash
(for n in 1 2 3; do
  printf '{"create":{"_index":"logs","_id":"EVENTS:%s"}}\n{"n":%s}\n' $n $n
  sleep 1
done) | curl -sN -X POST "http://localhost:9200/_bulk/stream" -T - \
  -H 'content-type: application/x-ndjson'
# {"took":3,"errors":false,"items":[{"create":{"_index":"logs","_id":"EVENTS:1", ...
# {"took":2,"errors":false,"items":[{"create":{"_index":"logs","_id":"EVENTS:2", ...
# {"took":2,"errors":false,"items":[{"create":{"_index":"logs","_id":"EVENTS:3", ...
```

Each line of the response is the answer of one `_bulk`, and says which documents are durable.

| Parameter | When a batch is written |
|---|---|
| none | with each chunk that arrives |
| `batch_size=500` | after 500 operations |
| `batch_interval=2s` | 2 seconds after its first operation |
| both | whichever comes first |

- A batch also ends at 4 MB. `limits.max_body_bytes` limits one operation, not the stream.
- A document that fails is an item of its batch's answer. A line that cannot be read ends the stream, with the error as its last answer.
- After a dropped connection, send everything again that got no answer. With `create` and stable `_id`s, nothing is written twice.
- Every batch costs an fsync, so many small ones are slower than a few large ones. Set `batch_size` or `batch_interval` when documents come fast.
- The other parameters of `_bulk`, such as `pipeline` and `refresh`, apply to each batch.

In OpenSearch the same requests need the plugin `transport-reactor-netty4` and `http.type: reactor-netty4`.

### Ordering

Items of one request are applied in order. Requests sent at the same time are not ordered against each other. To
keep the order of a stream, send one request at a time per stream or partition, and acknowledge in order.

### Keep the order of another system

A connector that copies a database can send two changes of a row in the wrong order, for instance after a retry. Give each write the row's own version, and the late one is refused:

```bash
curl -X PUT "http://localhost:9200/stock/_doc/42?version=17&version_type=external" \
  -H 'content-type: application/json' -d '{"left": 3}'
# {"_index":"stock","_id":"42","_version":17,"result":"created", ...}

curl -X PUT "http://localhost:9200/stock/_doc/42?version=16&version_type=external" \
  -H 'content-type: application/json' -d '{"left": 4}'
# 409: [42]: version conflict, current version [17] is higher or equal to the one provided [16]
```

- The version is any whole number from 0 that grows with each change: a row version, a log position, a time in milliseconds.
- `external_gte` also takes the version that the document has, so that a repeated write succeeds.
- In `_bulk`, put both into the action line: `{"index": {"_id": "42", "version": 17, "version_type": "external"}}`. Treat a 409 as done: the index has something newer.
- Send deletes with a version too. A late write after the delete is refused while Edgewit remembers the deleted document.
- `_reindex` with `"dest": {"index": "new", "version_type": "external"}` copies documents with their versions, and leaves those that are newer in `new`.

### What each answer means

| Answer | Meaning | What to do |
|---|---|---|
| Item 200 or 201 | Written and durable | Acknowledge |
| Item 409 `version_conflict_engine_exception` on a `create` | Written before | Acknowledge |
| Item 404 `index_not_found_exception` | The index does not exist, and [`action.auto_create_index`](../clients/#things-to-set) keeps a write from creating it | Retry later; create the index, or allow its name |
| Item 429 or 5xx | Not written this time | Retry later |
| Any other item 4xx, such as `strict_dynamic_mapping_exception` or `mapper_parsing_exception` | The document itself is wrong | Do not retry; log it, or route it to a dead-letter store |
| Request 400 or 413 | The request was refused as a whole: a line that is not JSON, or a body over the limit | Split the request to find the document at fault |
| Request 429 `rejected_execution_exception` | The node is working on as many bytes of writes as it takes at once | Send the same request again later; if it is larger than the limit on its own, split it |
| Request 401 | Missing or wrong credentials | Fix them; the data stays valid |
| Request or item 403 | The user may not write to that index | Give its role the permission |
| Request 503 | Edgewit is recovering after a restart | Retry later |
| No answer: connection refused or reset, timeout | Unknown; some batches may be written | Retry the same request |

Retry with exponential backoff, and keep retrying: while you wait, your broker or buffer holds the data.

### Backpressure

Edgewit reads a `_bulk` body as it arrives and reads the next part only after the previous batch is written, so a
busy Edgewit slows the sender down through TCP flow control. When all clients together have more than
`indexing_pressure.memory.limit` in flight, 10% of the node's memory by default, further writes get a 429, as in
OpenSearch. Nothing of a refused request is written, unless it was sent without a `Content-Length`. In a cluster a
`_bulk` can also answer 200 with a 429 for some of its items, when the node that holds their shard is busy (5.1.0),
and so can a node alone with [admission control](../sharing-a-node/#refuse-new-work-when-the-node-is-busy) (28.4.0): send those items again. Waiting for
each answer before sending the next request, and waiting longer after a 429, is all the flow control a producer needs.

### Read the document that an update leaves

An update with `_source` answers with the document, so a counter or a status needs no read after the write (22.2.0). `_source` takes what a search takes: `true`, a field, a list, or `includes` and `excludes`:

```bash
curl -X POST 'localhost:9200/orders/_bulk?filter_path=items.update.get' -H 'content-type: application/x-ndjson' --data-binary '
{"update": {"_id": "17"}}
{"doc": {"status": "sent"}, "_source": ["status", "customer"]}
'
```

```json
{"items": [{"update": {"get": {"_seq_no": 8, "_primary_term": 1, "found": true, "_source": {"customer": "ada", "status": "sent"}}}}]}
```

It is the document as this update left it, whatever was written since. `POST /{index}/_update/{id}` takes `_source` in its body too.

## An example: the sidecar

The repository holds an example that follows this contract:
[`crates/edgewit-sidecar`](https://github.com/viljami/edgewit/tree/main/crates/edgewit-sidecar). It is **not part of
Edgewit**: it is not in the Edgewit image, CI does not build or test it, and it is no supported interface. It shows
what the contract makes possible, and is a starting point if you build your own.

`edgewit-sidecar nats` reads a NATS JetStream stream through a durable pull consumer; `edgewit-sidecar iggy` reads
every partition of an Apache Iggy topic. Each message, a JSON object, becomes a `create` with an `_id` from its place
in the broker (`<stream>:<sequence>`, or `<stream>:<topic>:<partition>:<offset>`), and is acknowledged to its broker
only after Edgewit acknowledged its document. A message delivered again answers 409 and is acknowledged; one Edgewit
rejects is logged and acknowledged, so it never blocks the stream. Its own tests stream three thousand messages
through it against real NATS and Iggy servers, `kill -9` the sidecar and then Edgewit in the middle, and check that
every message is exactly one document, written once.

```sh
cargo build --release --manifest-path crates/edgewit-sidecar/Cargo.toml
crates/edgewit-sidecar/target/release/edgewit-sidecar --help
```

Its [README](https://github.com/viljami/edgewit/tree/main/crates/edgewit-sidecar) and
[ADR 0030](https://github.com/viljami/edgewit/blob/main/docs/adr/0030-sidecar-ingestion.md) have the details.

## Data streams

A data stream is one name for documents that are only ever added, such as logs. Vector, Fluent Bit and Data Prepper can
write to one. A template says which names are streams, and the first write creates the stream (6.1.0):

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_index_template/logs -H 'content-type: application/json' -d '{
  "index_patterns": ["logs-*"],
  "data_stream": {},
  "template": {"mappings": {"properties": {"service": {"type": "keyword"}}}}
}'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/logs-web/_doc -H 'content-type: application/json' -d '{
  "@timestamp": "2026-12-22T12:00:00Z", "service": "web"
}'
# {"_index":".ds-logs-web-000001", ...}
curl -u "admin:$EDGEWIT_PASSWORD" 'localhost:9200/logs-web/_search?pretty'
```

- **Write to the stream** with `create` in `_bulk`, `_create/{id}`, `?op_type=create`, or `POST /{stream}/_doc` without
  an id. An `index` action, an update or a delete is a 400.
- **Every document needs one `@timestamp`.** For another field, set `"data_stream": {"timestamp_field": {"name": "time"}}`.
- **To correct a document,** update or delete it in its backing index, the `_index` that a search shows.
- **Roles name the stream:** a permission on `logs-*` covers `.ds-logs-web-000001` too.
- **Start a new backing index** with `POST /logs-web/_rollover`. Writes go to `.ds-logs-web-000002` from then on, and a
  search of `logs-web` reads both (6.1.0).
- **Delete it all** with `DELETE /_data_stream/logs-web`.
- **In a cluster,** upgrade every node first: until then `data_stream` in a template is a 400.

### Move an index into a stream

An index from before the stream can join it, name and documents unchanged (25.5.0):

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/_data_stream/_modify -H 'content-type: application/json' -d '{
  "actions": [{"add_backing_index": {"data_stream": "logs-web", "index": "old-web-logs"}}]
}'
```

- **The index needs `@timestamp` as a `date`,** or the field that the stream uses instead.
- **A search of `logs-web` reads it too.** New documents still go to the newest `.ds-logs-web-…` index.
- **`remove_backing_index` takes an index out** and keeps it, except the one that takes the writes.
- **All actions of a request happen, or none.**

### Give a stream an alias

An application that uses `logs` can move from an index to a data stream without a new name (8.1.0). The alias covers both,
and the stream takes the writes:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/_aliases -H 'content-type: application/json' -d '{
  "actions": [
    {"add": {"index": "logs-2026", "alias": "logs", "is_write_index": false}},
    {"add": {"index": "logs-web", "alias": "logs", "is_write_index": true}}
  ]
}'
```

- **Remove the old index** from the alias, or delete it, once its data is no longer needed.
- **A write needs `"is_write_index": true`** on one stream or index, and to a stream it needs `create`.
- **`filter`** makes an alias that shows a part: `{"filter": {"term": {"level.keyword": "error"}}}`.
- **A rollover keeps the aliases.** `POST /logs/_rollover` rolls the stream over that takes the writes.
- **`DELETE /logs-web/_alias/logs`** removes the alias from the stream. If the template has it too, remove it there as
  well, or the next backing index gets it again.
- **In a cluster,** every node must run 8.1.0 or later first.

OpenSearch 3.10.1 has no aliases of data streams.

### Keep seven days

A policy rolls the stream over and deletes each backing index in its turn. This one starts a new index every day or at
1 GB, and deletes an index seven days after its rollover:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_plugins/_ism/policies/logs -H 'content-type: application/json' -d '{
  "policy": {
    "description": "Seven days of logs",
    "default_state": "hot",
    "states": [
      {
        "name": "hot",
        "actions": [{"rollover": {"min_index_age": "1d", "min_size": "1gb"}}],
        "transitions": [{"state_name": "gone", "conditions": {"min_rollover_age": "7d"}}]
      },
      {"name": "gone", "actions": [{"delete": {}}], "transitions": []}
    ],
    "ism_template": {"index_patterns": ["logs-*"], "priority": 1}
  }
}'
```

`ism_template` puts every backing index created after the policy under it. For a stream that exists already, add it with
`POST /_plugins/_ism/add/logs-web` and `{"policy_id": "logs"}`. `GET /_plugins/_ism/explain/logs-web` shows where each
index stands. To find the ones that are stuck, send a filter (25.2.0):

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/_plugins/_ism/explain -H 'content-type: application/json' -d '{"filter": {"failed": true}}'
```

The filter takes `policy_id`, `state`, `action_type` and `failed`. Indices without a policy are always listed, and
`total_managed_indices` counts the matches.

### A day, but not an empty one

One condition of a `rollover` is enough, so a quiet stream gets a new index every day. Two options change that (24.1.0):

```json
{"rollover": {
  "any_of": [
    {"min_index_age": "1d", "min_doc_count": 1000},
    {"min_primary_shard_size": "10gb"}
  ],
  "prevent_empty_rollover": true
}}
```

- **`any_of` holds groups.** All conditions of a group must hold, and one group is enough: here a day and 1,000 documents,
  or a shard of 10 GB. Conditions beside `any_of` are refused.
- **`prevent_empty_rollover` keeps an index without documents**, however old it is.
- **`"copy_alias": true` gives the new index the other aliases** of the old one, with their filters and routing.
- **An index can sit out:** with the setting `plugins.index_state_management.rollover_skip` the action ends without a new
  index.

`explain` shows each condition beside what the index has:

```json
{"message": "Pending rollover of index [index=logs-000001]",
 "conditions": {"any_of": [
   {"min_index_age": {"condition": "1d", "current": "1.2d", "creationDate": 1798243200000},
    "min_doc_count": {"condition": 1000, "current": 12}},
   {"min_primary_shard_size": {"condition": "10gb", "current": "7.6kb", "shard": 0}}]}}
```

### Shrink what you keep

An index that takes no more writes can cost less before it goes. Put a state between `hot` and `gone` (7.11.0):

```json
{
  "name": "warm",
  "actions": [
    {"force_merge": {"max_num_segments": 1}},
    {"replica_count": {"number_of_replicas": 0}}
  ],
  "transitions": [{"state_name": "gone", "conditions": {"min_rollover_age": "30d"}}]
}
```

and let `hot` lead to it with `"state_name": "warm"` and `"min_rollover_age": "1d"`. These actions change an index:

| Action | What it does |
|---|---|
| `{"read_only": {}}`, `{"read_write": {}}` | Stops the writes with the [`write` block](../configuration/#block-an-index), or lets them in again |
| `{"force_merge": {"max_num_segments": 1}}` | Stops the writes and merges each shard down to that many segments. The policy goes on when the merge has ended |
| `{"replica_count": {"number_of_replicas": 0}}` | Changes the number of replicas |
| `{"index_priority": {"priority": 10}}` | Sets `index.priority` |
| `{"close": {}}`, `{"open": {}}` | Closes the index, which keeps its files and frees its memory, or opens it |

- Each action is one step or more, and an index takes one step every `ism.job_interval_secs` (5 minutes by default).
- A failed action is tried 3 more times, after 1, 2 and 4 minutes at the earliest (the wait since 30.2.0).
  `"retry": {"count": 5, "backoff": "constant", "delay": "10m"}` beside it makes that 5 times, 10 minutes apart; `linear` waits 10, 20, 30 minutes.
  `"timeout": "2h"` ends an action that takes longer, its waits included. `explain` shows the reason in `info.cause`.
- A closed index has no document count and no size, so leave a state that closes it by age.
- In a cluster, every node must run 7.11.0 or later before a policy may name them.

### Move, summarize and tell

An index can leave a summary behind, change its alias and tell a channel before it goes (23.1.0):

```json
{
  "name": "warm",
  "actions": [
    {"alias": {"actions": [{"remove": {"alias": "logs-hot"}}, {"add": {"alias": "logs-warm"}}]}},
    {"rollup": {"ism_rollup": {
      "description": "Bytes per hour and host",
      "target_index": "logs-hourly",
      "page_size": 200,
      "dimensions": [
        {"date_histogram": {"source_field": "@timestamp", "fixed_interval": "60m", "timezone": "UTC"}},
        {"terms": {"source_field": "host"}}
      ],
      "metrics": [{"source_field": "bytes", "metrics": [{"sum": {}}, {"max": {}}]}]
    }}},
    {"notification": {
      "channel": {"id": "ops"},
      "message_template": {"source": "{{ctx.index}} is summarized in logs-hourly"}
    }}
  ],
  "transitions": [{"state_name": "gone", "conditions": {"min_rollover_age": "7d"}}]
}
```

| Action | What it does |
|---|---|
| `alias` | Adds aliases to the index and removes them. The changes happen together or not at all. They name no index: it is always the one under the policy |
| `allocation` | Sets the node attributes that the shards `require`, `include` or `exclude`, as in [`index.routing.allocation`](../clustering/) |
| `rollup` | Makes a [rollup job](../rollups/) of the index, runs it once, and goes on when it has finished |
| `transform` | The same with a [transform](../transforms/), under `ism_transform` |
| `shrink` | Copies the index into one with fewer shards, below |
| `notification` | Sends a message to a [channel](../notifications/). `ctx` holds what `explain` shows of the index |

- The jobs run with the permissions of the user who wrote the policy. If that user may not read the index or write the
  target, the action fails, and `explain` says so.
- Several indices can share one `target_index`. Each index gets a job of its own, which stays listed under
  `_plugins/_rollup/jobs` or `_plugins/_transform`.
- `notification` also takes OpenSearch's `destination` with the address of a Slack, Chime or other webhook in it. Everyone
  who may read policies can read that address, so prefer a channel.
- In a cluster, every node must run 23.1.0 or later before a policy may name them.

#### Fewer shards for old data

Four shards share the writes of a busy day. A week later they only cost memory, and every search asks all four. `shrink`
makes one of them:

```json
{"shrink": {
  "num_new_shards": 1,
  "target_index_name_template": {"source": "small-{{ctx.index}}"},
  "switch_aliases": true
}}
```

- Say how many shards you want with one of `num_new_shards`, `max_shard_size` (`"30gb"`) or `percentage_of_source_shards`
  (`0.5`). The copy gets the nearest number that divides the old one: 5 asked of 12 gives 4.
- Choose a name that the `index_patterns` of the policy leave out. The default, `<index>_shrunken`, matches `logs-*`, and the
  policy would start again on the copy.
- The index must be green. Without replicas, add `"force_unsafe": true`.
- Writes stop while the copy is made. Then the old index takes them again, and the copy keeps its write block.
- The old index stays until you delete it, for example with a `delete` action in the next state. Check that searches use the
  copy by then: `switch_aliases` moves the aliases, and `aliases` gives the copy new ones.

### Try a policy first

`simulate` shows what a policy would do next with your indices, and does nothing (23.4.0). Give it a stored `policy_id`, or the
`policy` itself:

```http
POST _plugins/_ism/simulate
{"policy_id": "logs", "indices": ["logs-*"]}
```

```json
{"simulate_results": [{
  "index_name": "logs-2026-12-21", "index_uuid": "…", "policy_id": "logs", "is_managed": true,
  "current_state": "hot", "current_action": "transition",
  "transition_evaluation": [{
    "state_name": "gone", "condition_met": false,
    "condition_type": "min_index_age", "current_value": "5.2d", "required_value": "7d"
  }],
  "next_state": null
}]}
```

`next_state` is where the first condition that is met leads. While the state still has actions to do, the answer shows the
next one as `current_action` and no transitions. `max_total_size` and `min_free_disk` look at every disk, so they are judged
only when the policy runs.

### Change a policy under way

An index keeps the version of the policy that it started with. `PUT` a better version, then hand it to the indices that are
under way (23.4.0):

```http
POST _plugins/_ism/change_policy/logs-*
{"policy_id": "logs", "include": [{"state": "hot"}]}
```

- The index stays in the state it is in and goes on by the new version when ISM runs next. If the actions of that state are not
  the same kinds as before, it finishes them first.
- `"state": "warm"` sends it to that state instead.
- `include` picks the indices in these states. Without it, every index that the path names changes.
- An index that has completed its policy does not take the change, as in OpenSearch: `remove` it and `add` it again.

When an action has failed for the last time, the index waits for you. Say so in the policy, beside `states`, and a
[channel](../notifications/) hears of it:

```json
"error_notification": {
  "channel": {"id": "ops"},
  "message_template": {"source": "{{ctx.index}} is stuck in {{ctx.state.name}}: {{ctx.info.message}}"}
}
```

Remove the cause, then let the index try again. `{"state": "warm"}` as the body starts from that state:

```http
POST _plugins/_ism/retry/logs-2026-12-21
```

Change the policy of a failed index after the retry, not before: a failed index does not take the change.

A state can also end by three more conditions:

| Condition | The state ends |
|---|---|
| `{"min_state_age": "2d"}` | when the index has been in it for two days |
| `{"no_alias": true}` | when no alias points to the index. `false` waits for one |
| `{"cron": {"cron": {"expression": "0 3 * * SUN", "timezone": "Europe/Helsinki"}}}` | at the next Sunday, 03:00, after its actions are done |

### See what a policy did

`explain` shows where an index is now. How it got there, and what happened to an index that is gone, is in the history (30.2.0): one document for each step.

```sh
curl 'localhost:9200/.opendistro-ism-managed-index-history-*/_search?filter_path=hits.hits._source' \
  -H 'Content-Type: application/json' -d '{
  "query": {"term": {"managed_index_meta_data.index.raw": "logs-2026.11"}},
  "sort": "managed_index_meta_data.history_timestamp",
  "_source": ["*.info.message", "*.history_timestamp"]}'
# Successfully initialized policy: logs
# Transitioning to gone [index=logs-2026.11]
# Failed to create snapshot [index=logs-2026.11]
# Successfully started snapshot [index=logs-2026.11]
# Successfully created snapshot [index=logs-2026.11]
# Successfully deleted index [index=logs-2026.11]
```

Search for `managed_index_meta_data.step.step_status: failed` to find every step that failed in the last 30 days. Waiting for a condition is no step, so
an index that stays hot for a week adds nothing in that week.

The history needs no upkeep: it goes on in a new index when it is a day old, and an index is deleted after 30 days.
[Seven settings](../configuration/) change that, and `plugins.index_state_management.history.enabled: false` turns it off.

### Keep a disk from filling up

Seven days of logs fit on the disk until a busy week. Two conditions of Edgewit's own delete the oldest indices by the
space they take (7.14.0):

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_plugins/_ism/policies/budget -H 'content-type: application/json' -d '{
  "policy": {
    "description": "At most 50 GB of logs, and a tenth of the disk free",
    "default_state": "hot",
    "states": [
      {
        "name": "hot",
        "actions": [{"rollover": {"min_index_age": "1d", "min_size": "5gb"}}],
        "transitions": [
          {"state_name": "gone", "conditions": {"max_total_size": "50gb"}},
          {"state_name": "gone", "conditions": {"min_free_disk": "10%"}}
        ]
      },
      {"name": "gone", "actions": [{"delete": {}}], "transitions": []}
    ],
    "ism_template": {"index_patterns": ["logs-*"], "priority": 1}
  }
}'
```

| Condition | Met by |
|---|---|
| `"max_total_size": "50gb"` | The oldest indices of the policy, once all of them take more than 50 GB. Replicas count |
| `"min_free_disk": "10%"` or `"20gb"` | The oldest indices of the policy on a disk with less free, as many as it takes |

- The index that takes the writes stays, and so does the newest index of the policy. An alias of one index takes writes:
  give an alias that you only read from `"is_write_index": false`, or its index stays too. (Before 9.0.0, such an index
  went unless its alias had `"is_write_index": true`.)
- One index goes at a time, so roll over at about a tenth of the budget: 5 GB for 50 GB.
- The policy looks every `ism.job_interval_secs` (5 minutes by default). Leave room for what arrives in between.
- `min_free_disk` counts every file on the disk. If another program fills it, the policy deletes all its indices but the
  newest. On a shared disk, use `max_total_size`.
- Add `{"min_rollover_age": "7d"}` as a third transition, and whichever comes first deletes.
- `GET /_plugins/_ism/explain/logs-web` shows the limit and the present figure in `info.conditions`.
- In a cluster, every node must run 7.14.0 or later before a policy may name them.

## Copy and rewrite gently

`_reindex`, `_update_by_query` and `_delete_by_query` run as fast as the disk allows, and searches get slower meanwhile. Give
them a rate (25.3.0):

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X POST 'localhost:9200/logs/_update_by_query?scroll_size=100&requests_per_second=500&wait_for_completion=false'
# {"task":"AaKf7LvBQALKdXBXGPu2:7"}
```

After each batch of 100 documents the job rests for 0.2 seconds, so a million documents take 34 minutes. When the
morning's traffic comes, slow it down without starting again, or let it run free with `-1`:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X POST 'localhost:9200/_update_by_query/AaKf7LvBQALKdXBXGPu2:7/_rethrottle?requests_per_second=50'
```

- `GET /_tasks/{id}` shows the rate, `throttled_millis` (the rests so far) and `throttled_until_millis` (what is left of this
  one).
- Without `scroll_size` a batch has 1,000 documents. At 50 a second that is one burst every 20 seconds, so choose a small
  batch for a slow rate. `_reindex` has `source.size` instead.
- In a cluster the data nodes share the rate.
- `DELETE /_tasks/{id}` forgets the result of a job that is done.

### Only some of the matches

A `sort` with `max_docs` takes the first documents of an order (34.0.0). This deletes the 1,000 oldest lines:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X POST 'localhost:9200/logs/_delete_by_query?max_docs=1000&sort=@timestamp:asc' \
  -H 'content-type: application/json' -d '{"query": {"match_all": {}}}'
```

`_update_by_query` takes the same parameters, and `_reindex` has them in `source`. This copies the 500 best answers to a
question:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/_reindex -H 'content-type: application/json' -d '{
  "max_docs": 500,
  "source": { "index": "logs", "query": { "match": { "message": "disk full" } }, "sort": ["_score"] },
  "dest": { "index": "disk-trouble" }
}'
```

| In the search body | Takes |
|---|---|
| `min_score`, `post_filter` | the matches that pass |
| `slice` | one part of the matches, so that several clients can share a job |
| `terminate_after` | what each shard finds before it has this many |
| `timeout` | everything, or nothing with a 408 when the search takes longer |

In a cluster `max_docs` holds for all nodes together.

## Ingest pipelines

A pipeline changes each document on its way in, as in OpenSearch. Store one, then name it on a write, in a `_bulk`
action, or in the index setting `index.default_pipeline`:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_ingest/pipeline/logs -H 'content-type: application/json' -d '{
  "description": "Clean up log lines",
  "processors": [
    { "date": { "field": "ts", "formats": ["ISO8601"] } },
    { "lowercase": { "field": "level" } },
    { "remove": { "field": "ts" } }
  ]
}'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST 'localhost:9200/logs/_doc?pipeline=logs' -H 'content-type: application/json' \
  -d '{"ts": "2026-12-19T08:00:00Z", "level": "WARN", "message": "disk 91% full"}'
```

Try a pipeline on sample documents first with `POST /_ingest/pipeline/logs/_simulate` (add `?verbose=true` to see
each processor's output). `index.final_pipeline` runs after the others and may not move a document to another index.

Edgewit runs 45 processors:

| For | Processors |
|---|---|
| Fields | `set`, `append`, `remove`, `remove_by_pattern`, `rename`, `copy`, `dot_expander` |
| Values | `lowercase`, `uppercase`, `trim`, `urldecode`, `convert`, `bytes`, `split`, `split_to_fields`, `join`, `sort`, `gsub`, `date`, `html_strip` |
| Parsing | `grok`, `dissect`, `kv`, `csv`, `json`, `user_agent`, `geoip`, `ip2geo` (25.7.0), `geojson-feature` |
| Ids and routing | `fingerprint`, `community_id`, `date_index_name`, `hierarchical_routing`, `acl_routing`, `temporal_routing` |
| Models | `text_embedding`, `text_chunking`: [search by meaning](../semantic-search/) (22.7.0); `text_image_embedding`: [pictures too](../semantic-search/#pictures) (38.1.0); `sparse_encoding`: [words that a model finds](../sparse-search/) (22.9.0); `ml_inference`: [ask a model anything](../ask-a-model/) (22.10.0) |
| Flow | `pipeline`, `foreach`, `split_document`, `drop`, `fail`, and `script`: [a script in a pipeline](#scripts-and-conditions) (35.1.0) |

`date` reads every [format of a date field](../mappings/#date-formats). The names of months are `Jan` to `Dec`, for `MMMM` too, unless `locale` names
a language. A date without a year, as syslog sends them, is of this year (13.0.0):

```json
{ "date": { "field": "when", "formats": ["d MMMM yyyy", "MMM d HH:mm:ss"], "locale": "en", "timezone": "Europe/Helsinki" } }
```

Each takes `if`, `ignore_failure` and `on_failure`, most take `ignore_missing`, and values may be Mustache templates. A processor that is not in
the table is refused when the pipeline is stored.

A `gsub` whose replacement would grow a value past 64 MiB fails that document with a 400, so a short pattern with a
long replacement cannot exhaust a node's memory (28.4.0).

With security on, a pipeline moves a document only to an index its user may write to. Other documents fail with a 403.

A pipeline may set `_index`, `_id` and `_routing`, which `date_index_name` does for daily indices. In a cluster the node you
write to runs the pipelines and then sends the document to its shard, so spread your writes over the nodes. This needs
7.13.0 on every node: with an older one in the cluster, a pipeline that sets `_index` or `_id` is a 400.

### Scripts and conditions

`if` says when a processor runs, and `script` does what no processor does (35.1.0):

```sh
curl -X PUT 'localhost:9200/_ingest/pipeline/requests' -H 'Content-Type: application/json' -d '{
  "processors": [
    { "drop": { "if": "ctx.path == \"/health\"" } },
    { "set": { "field": "level", "value": "error", "if": "ctx.status != null && ctx.status >= 500" } },
    { "script": {
        "source": "ctx.seconds = ctx.remove(\"millis\") / params.per; ctx._index = \"requests-\" + ctx.team",
        "params": { "per": 1000.0 }
    } }
  ]
}'

curl -X POST 'localhost:9200/_ingest/pipeline/requests/_simulate?verbose=true' -H 'Content-Type: application/json' -d '{
  "docs": [{ "_source": { "path": "/cart", "status": 200, "millis": 1500, "team": "shop" } }]
}'
```

`_simulate` shows `skipped` for the first two, with their `if`, and the document `{"path": "/cart", "status": 200, "seconds": 1.5, "team": "shop"}`
on its way to `requests-shop`.

- `ctx` holds the fields themselves (`ctx.status`, not `ctx._source.status`), and `ctx._index`, `ctx._id` and `ctx._routing`.
- A field that is missing is `null`. `ctx.user?.name` reads `name` only if there is a `user`; `ctx.user.name` fails.
- An `if` cannot change `ctx`. When it fails, the pipeline's `on_failure` handles it, not that of its processor.
- A `script` also has `Processors.json`, `bytes`, `urlDecode`, `lowercase` and `uppercase`, and texts have `sha1()` and `sha256()`.
- A script that fails leaves the document as it was.

[Scripts](../scripts/) has the language, stored scripts and the limits.

### Count what a pipeline does

`_nodes/stats/ingest` counts for each node how often a pipeline and each of its processors ran, how often they failed, and how long they took:

```sh
curl 'localhost:9200/_nodes/stats/ingest?filter_path=nodes.*.ingest.pipelines.requests'
```

A processor with an `if` has the type `conditional` and counts the documents for which the condition held. One with `ignore_failure` or `on_failure` counts its failures too, so errors that no
client sees show up here. The counts start at 0 when the server starts, and go on after a change that keeps the number and types of the processors.

`_nodes/stats/script_cache` counts the scripts compiled for each purpose. A number that grows with every request is a script with values in its text: give them as `params`, and it is
compiled once.

### Pipelines and updates

Since 33.0.0 updated documents go through the pipelines of their index too:

| Request | What its pipelines get |
|---|---|
| `_update` | the whole document that the update leaves, unless the update changes nothing |
| `update` in a `_bulk` | the `upsert`, or the `doc` with `doc_as_upsert`; a `doc` alone runs none |
| `_update_by_query` | each document that matches |

So `_update_by_query` runs a new pipeline on the documents that are there already:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X POST 'localhost:9200/logs/_update_by_query?pipeline=clean'
```

A pipeline that appends to a list appends again with each update. An updated document stays where it is: a pipeline that changes its `_index` or `_id`, or splits it, is refused with a 400.

### Features of a map

Map tools write places as GeoJSON features, with what is known of a place under `properties`. `geojson-feature` (22.8.0) makes
the properties fields of the document and puts the geometry into the field you name, such as a `geo_shape`:

```json
{ "geojson-feature": { "field": "area" } }
```

| | Document |
|---|---|
| Sent | `{"type": "Feature", "properties": {"name": "Harbour"}, "geometry": {"type": "Point", "coordinates": [24.96, 60.16]}}` |
| Indexed | `{"name": "Harbour", "area": {"type": "Point", "coordinates": [24.96, 60.16]}}` |

It takes one feature per document. For a file with a `FeatureCollection`, use the next section.

### Upload a map

A city publishes its districts as one GeoJSON file. One request makes an index of it, with a document for each district
(25.7.0):

```sh
jq '{index: "districts", type: "geo_shape", data: [.]}' districts.geojson |
  curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/_plugins/geospatial/geojson/_upload \
    -H 'content-type: application/json' --data-binary @-
```

```json
{"took": 12, "errors": false, "total": 60, "success": 60, "failure": 0}
```

The shape is in the field `location` and the properties are fields beside it, so [a search by
place](../mappings/#shapes-on-the-map) or a region map in Dashboards can use the index right away.

- **`POST` makes a new index,** and is a 400 when it is there. `PUT` adds to an index, or makes it.
- **`field` gives the shapes another field** than `location`. For points, `"type": "geo_point"` lets you search by distance.
- **A feature's `id` is the document's `_id`,** so a second upload with `PUT` replaces the district instead of adding it twice.
- **A feature that fails doesn't stop the others.** `failures` has its `id` and why.
- **An upload has up to 10,000 features** and 100 MB. Cut a larger file into several. The settings
  `plugins.geospatial.geojson.max_…` limit single shapes: 10,000 corners and 1,000 holes by default.
- **With security on,** a user needs `cluster:admin/upload_geojson_action`, `cluster:admin/ingest/pipeline/put` and
  `cluster:admin/ingest/pipeline/delete`, as in OpenSearch, and the right to write to the index.

`GET /_plugins/geospatial/_upload/stats` counts the uploads of all nodes since they started.

### One document into many

A gateway sends one message with 100 readings, and you want to search readings. `split_document` (9.0.0) makes a document of
each. It is Edgewit's own: in OpenSearch a pipeline gives one document for each it gets.

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_ingest/pipeline/readings -H 'content-type: application/json' -d '{
  "processors": [ { "split_document": { "field": "readings", "add_to_root": true } } ]
}'
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT 'localhost:9200/sensors/_doc/m1?pipeline=readings' -H 'content-type: application/json' \
  -d '{"gateway": "gw-01", "readings": [{"sensor": "t-001", "celsius": 21.4}, {"sensor": "t-002", "celsius": 19.8}]}'
```

`sensors` now holds two documents, each with the message's other fields:

| `_id` | Document |
|---|---|
| `m1-0` | `{"gateway": "gw-01", "sensor": "t-001", "celsius": 21.4}` |
| `m1-1` | `{"gateway": "gw-01", "sensor": "t-002", "celsius": 19.8}` |

| Option | What it does |
|---|---|
| `field` | The list to split by. Anything but a list is an error |
| `add_to_root` | Puts the fields of each element among the document's. They win over fields of the same name |
| `target_field` | Without `add_to_root`: the field that gets the element. Default: `field` |
| `ignore_missing` | Leaves a document without the list whole |

- **Send an `_id`,** and a retry writes the same documents again. Without one, a retry adds new ones. A message sent again with
  a shorter list leaves the last documents of the longer one.
- **Later processors run on each document,** and so does the final pipeline. `{{_ingest._split}}` is the number of the element.
- **A document that fails in the pipeline keeps the whole message out,** unless an `on_failure` handles it. An empty list writes
  nothing.
- **The answer has one item for a message,** in `_bulk` too: the first document that failed, or else the first. `split_into` lists
  what became of each.
- **Limits:** 10,000 documents and 64 MiB of repeated fields for a message (a 400), 256 MiB for a request (a 429: send fewer
  messages at a time). The repeated fields also count towards `indexing_pressure.memory.limit`, 10% of the node's memory for all
  writes together (10.0.0), so a node with 1 GB has room for about 100 MB. `if_seq_no` is a 400, and `foreach` cannot contain the processor.
- **In a cluster,** every node must run 9.0.0 or later first.

### Documents that belong together, on one shard

A search asks every shard. When an index has 20 of them and a user only ever searches one customer's files, 19 answer with
nothing. Three processors (since 22.6.0) give each document a `_routing` made from one of its fields, so that what is read together
lives together:

| Processor | Documents share a shard when they have the same | Example |
|---|---|---|
| `hierarchical_routing` | first `anchor_depth` (2) segments of `path_field` | `/acme/finance/2026/q1.pdf` and `/acme/finance/plan.pdf` |
| `acl_routing` | value of `acl_field` | `"team": "sales"` |
| `temporal_routing` | `hour`, `day`, `week` or `month` (`granularity`) of `timestamp_field` | `2026-12-26T06:15:00Z` and `2026-12-26` |

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_ingest/pipeline/files -H 'content-type: application/json' -d '{
  "processors": [ { "hierarchical_routing": { "path_field": "path", "anchor_depth": 1 } } ]
}'
```

The [search processors of the same names](../search-pipelines/#ask-only-the-shards-that-know) then read the field from the query and
ask one shard.

- `path_separator` is `/` when nothing else is said. Separators at the ends and repeated ones do not count.
- `temporal_routing` reads the time with `format` (`strict_date_optional_time`), on the clock that the text names: `23:30-05:00` is
  hour 23. Weeks are ISO weeks, such as `2026-W52`. `hash_bucket: true` routes by a number in place of the name.
- `acl_routing` writes to `target_field` when it is given.
- `override_existing: false` leaves a `_routing` that the write came with.
- **`GET`, `_update` and `DELETE` by id need the document's `_routing`,** which every hit shows.
- **Shards fill unevenly.** All writes of today go to one shard when the routing is the day. Take values that share the load, or
  let `index.routing_partition_size` spread each over several shards.

### Parsing log lines

`grok`, `dissect`, `kv`, `csv` and `html_strip` turn a raw line into fields. `grok` knows OpenSearch's 312 patterns
(`GET /_ingest/processor/grok` lists them) and takes your own in `pattern_definitions`:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_ingest/pipeline/access -H 'content-type: application/json' -d '{
  "processors": [
    { "grok": { "field": "message", "patterns": ["%{IP:client} %{WORD:method} %{URIPATHPARAM:path} %{NUMBER:bytes:int}"] } },
    { "kv": { "field": "path", "field_split": "&", "value_split": "=", "target_field": "query", "ignore_missing": true } },
    { "fingerprint": { "fields": ["client", "path"] } }
  ]
}'
```

`split_to_fields` (since 22.6.0) names the parts of a list in a text: `"target_fields": ["country", "city"]` makes two fields of
`Finland,Helsinki`. `dissect` is faster than `grok` when the line has fixed delimiters (`%{ts} %{level} %{msg}`). `fingerprint` hashes
fields into a stable id, and `community_id` gives a network flow the id Zeek and Suricata use. `date_index_name` sends
each document to a dated index such as `logs-2026-12-01`. `_reindex` runs a pipeline on stored documents with
`"dest": {"index": "...", "pipeline": "..."}`. Grok runs on Rust's `fancy-regex`, so rare Oniguruma syntax may match
differently.

### Browsers, systems and devices

`user_agent` (7.13.0) reads a browser's user agent string with the 1,103 expressions OpenSearch 3.10.1 ships:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/_ingest/pipeline/_simulate -H 'content-type: application/json' -d '{
  "pipeline": { "processors": [ { "user_agent": { "field": "agent" } } ] },
  "docs": [ { "_source": { "agent": "Mozilla/5.0 (iPhone; CPU iPhone OS 17_1_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.1.2 Mobile/15E148 Safari/604.1" } } ]
}'
```

The document gets this `user_agent`, next to the `original` string:

```json
{
  "name": "Mobile Safari",
  "version": "17.1.2",
  "os": { "name": "iOS", "version": "17.1.2", "full": "iOS 17.1.2" },
  "device": { "name": "iPhone" }
}
```

`properties` picks fields (`["name", "os"]`), `target_field` puts them elsewhere, and `"ecs": false` writes the flat
fields of older dashboards (`major`, `os_name`, `os_major`). What no expression knows is called `Other`. The first
document that needs the expressions makes the node load them, which takes 22 MB of memory.

### Places of IP addresses

`geoip` (7.13.0) adds the country, region, city and coordinates of an address, or the network it belongs to, from a
MaxMind database. OpenSearch ships GeoLite2 files. Edgewit doesn't, because MaxMind's licence wants old copies replaced
within 30 days, so bring your own:

1. Download [GeoLite2](https://dev.maxmind.com/geoip/geolite2-free-geolocation-data/) City, Country or ASN as `.mmdb`,
   with a free MaxMind account.
2. Put the files into `ingest-geoip` in the data directory, or into the directory `ingest.geoip.database_path` names. In a
   cluster, every node needs them.
3. Store a pipeline:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_ingest/pipeline/places -H 'content-type: application/json' -d '{
  "processors": [
    { "geoip": { "field": "client", "ignore_missing": true } },
    { "geoip": { "field": "client", "target_field": "network", "database_file": "GeoLite2-ASN.mmdb", "ignore_missing": true } }
  ]
}'
```

A document with `"client": "81.2.69.142"` then holds:

```json
{
  "geoip": {
    "continent_name": "Europe",
    "country_name": "United Kingdom",
    "country_iso_code": "GB",
    "region_iso_code": "GB-OXF",
    "region_name": "Oxfordshire",
    "city_name": "Abingdon",
    "location": { "lat": 51.7095, "lon": -1.3614 }
  },
  "network": { "ip": "81.2.69.142", "asn": 20712, "organization_name": "Andrews & Arnold Ltd", "network": "81.2.64.0/18" }
}
```

Map `geoip.location` as `geo_point` to search it by distance. An address the database doesn't know, such as `10.0.0.1`,
leaves the document as it is. `field` may be a list: the first known address counts, or each with `"first_only": false`.

To update a database, rename the new file over the old one (`mv`, not `cp`) and restart the node. If a file goes missing,
its pipelines stay stored, and their documents are refused with the name of the file.

### Places that stay up to date

`ip2geo` (25.7.0) needs no files. You name a datasource, and the cluster fetches its database, spreads it over the nodes and
reads it again every few days:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_plugins/geospatial/ip2geo/datasource/cities \
  -H 'content-type: application/json' -d '{
  "endpoint": "https://geoip.maps.opensearch.org/v1/geolite2-city/manifest.json",
  "update_interval_in_days": 3
}'
curl -u "admin:$EDGEWIT_PASSWORD" localhost:9200/_plugins/geospatial/ip2geo/datasource/cities
```

Once its `state` is `AVAILABLE`, a pipeline can use it:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_ingest/pipeline/cities -H 'content-type: application/json' -d '{
  "processors": [
    { "ip2geo": { "field": "client", "datasource": "cities", "properties": ["country_name", "city_name", "location"], "ignore_missing": true } }
  ]
}'
```

The answer goes to `ip2geo`, or to the field that `target_field` names. If `client` is a list, it is a list too.

You can also serve a database of your own, such as the rooms and sites of your internal networks. It takes two files on a web server:

- **A table** as CSV in a zip archive. The first column has networks, the others what you know of them, under the names in the
  first line:

  ```csv
  network,site,room
  10.1.0.0/24,Helsinki,Lobby
  10.1.7.0/24,Helsinki,Server room
  ```

- **A manifest** that says where the archive is. Change `sha256_hash` and `updated_at_in_epoch_milli` with each new version:

  ```json
  {
    "url": "https://files.example.com/sites.zip",
    "db_name": "sites.csv",
    "sha256_hash": "0f3a…",
    "updated_at_in_epoch_milli": 1798329600000,
    "valid_for_in_days": 30,
    "provider": "example"
  }
  ```

Good to know:

- **Private networks are denied by default.** For a server at `10.0.0.5`, set
  `plugins.geospatial.ip2geo.datasource.endpoint.denylist` with `PUT /_cluster/settings` to a list without `10.0.0.0/8`.
- **Networks should not overlap.** When several have the address, any one of them answers.
- **A new version replaces the old one in one step.** If it can't be read, or lacks a column, the old one stays.
- **After `valid_for_in_days` without a check that worked,** documents get `{"error": "ip2geo_data_expired"}` instead of a place.
- **With security on,** making a datasource needs `cluster:admin/geospatial/datasource/put`. Writing through the pipeline needs
  nothing more.
- **`geoip` is faster,** because it looks into a file. Take it for the highest rates.
