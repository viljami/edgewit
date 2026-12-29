---
title: Moving from OpenSearch
description: Copy indices from OpenSearch into Edgewit over HTTP with _reindex, and their mappings, templates, pipelines and aliases with a script.
---

Edgewit reads documents straight from a running OpenSearch, with OpenSearch's own `_reindex` request (6.2.0). Three
steps move an index: allow the old cluster, create the index, copy the documents.

## Allow the old cluster

A node connects only to the addresses its configuration names. The list is empty by default.

```toml
[reindex.remote]
allowlist = ["old.example.com:9200"]

[reindex.ssl]
certificate_authorities = ["/etc/edgewit/old-ca.pem"]
```

As environment variables, by OpenSearch's names:

```sh
reindex.remote.allowlist=old.example.com:9200
reindex.ssl.certificate_authorities=/etc/edgewit/old-ca.pem
```

- A pattern is `host:port`, and `*` stands for any text: `10.0.0.*:9200`.
- `certificate_authorities` is for a certificate that no public authority signed.
- In a cluster, give the list to every node a client may ask.
- A name that leads to the node's own machine, or to a link-local address such as `169.254.169.254`, is refused unless
  that address is on the list too.

## Create the index

`_reindex` copies documents. This script copies what surrounds them: ingest pipelines, component templates, index
templates of both kinds (the legacy ones since 10.0.0), [search templates](../search-templates/) (since 13.2.0), and the matching indices with their mappings, aliases and number
of shards. It needs `curl` and `jq`.

```sh
#!/bin/sh
# Copies pipelines, templates and the empty indices that match $1 from $OLD to $NEW.
set -eu

# Reads lines of {"name": …, "body": …} and puts each body at $1/<name>.
put() {
  while read -r item; do
    name=$(printf '%s' "$item" | jq -r .name)
    printf '%s/%s ' "$1" "$name"
    printf '%s' "$item" | jq .body | curl -sS -X PUT "$NEW$1/$name" -H 'Content-Type: application/json' -d @-
    echo
  done
}

curl -fsS "$OLD/_ingest/pipeline" | jq -c 'to_entries[] | {name: .key, body: .value}' | put /_ingest/pipeline
curl -fsS "$OLD/_component_template" |
  jq -c '.component_templates[] | {name, body: .component_template}' | put /_component_template
curl -fsS "$OLD/_index_template" |
  jq -c '.index_templates[] | {name, body: .index_template}' | put /_index_template
curl -fsS "$OLD/_template" | jq -c 'to_entries[] | {name: .key, body: .value}' | put /_template
curl -fsS "$OLD/_cluster/state/metadata?filter_path=metadata.stored_scripts" |
  jq -c '.metadata.stored_scripts // {} | to_entries[] | {name: .key, body: {script: .value}}' | put /_scripts
curl -fsS "$OLD/$1" | jq -c 'to_entries[] | {name: .key, body: (.value | {
    aliases, mappings, settings: (.settings.index | with_entries(select(.key |
      IN("number_of_shards", "number_of_replicas", "analysis", "max_ngram_diff"))))})}' | put ''
```

```sh
OLD=http://old.example.com:9200 NEW=http://localhost:9200 sh move.sh 'shop-*'
```

Each line of its output ends with Edgewit's answer. A template or mapping that uses something Edgewit does not have is
refused with a reason, and the [compatibility page](../../reference/compatibility/) says what to use instead. For a
cluster with users, add `-u user` to the `curl` commands.

Users and roles do not travel this way, because OpenSearch never shows a password's hash. Copy the security plugin's
YAML files instead: Edgewit [reads them as they are](../users-and-roles/).

## Copy the documents

```sh
curl -X POST 'localhost:9200/_reindex?wait_for_completion=false' -H 'Content-Type: application/json' -d '{
  "source": {
    "remote": { "host": "https://old.example.com:9200", "username": "reader", "password": "…" },
    "index": "shop-1"
  },
  "dest": { "index": "shop-1" }
}'
# {"task":"AaKf7LvBQALKdXBXGPu2:1"}

curl 'localhost:9200/_tasks/AaKf7LvBQALKdXBXGPu2:1?pretty'
```

To find it again among other tasks, send a name of your own in the header `X-Opaque-Id`. The answer and the task's `headers` have it (16.1.1).

The task counts `created` against `total`. When `completed` is `true`, `response` has the final counters, and
`failures` is empty when every document arrived.

| Field | Default | Meaning |
|---|---|---|
| `source.remote.host` | required | `http://<host>:<port>` or `https://<host>:<port>`, with a path if the cluster is behind one |
| `source.remote.username`, `password` | none | The login at the old cluster. It needs to read and scroll the index |
| `source.remote.headers` | none | Headers for every request, such as a token |
| `source.remote.socket_timeout`, `connect_timeout` | `30s` | How long to wait for an answer and for a connection |
| `source.index` | required | A name, a pattern or a list |
| `source.query`, `source._source` | everything | Which documents, and which of their fields |
| `source.size` | `1000` | Documents in a batch. An answer larger than 100 MB is refused: use fewer |
| `dest.op_type` | `index` | `create` keeps documents that are there already. A [data stream](../ingestion/#data-streams) needs it |

The password is in no log, task or answer. Ids and routing are kept; `_version` starts again at 1.

## Copy what changed since

Writers can keep using the old cluster during the first copy. Then run a second one for the documents that are new,
which leaves the others as they are:

```json
{
  "conflicts": "proceed",
  "source": {
    "remote": { "host": "https://old.example.com:9200", "username": "reader", "password": "…" },
    "index": "shop-1",
    "query": { "range": { "@timestamp": { "gte": "now-1d" } } }
  },
  "dest": { "index": "shop-1", "op_type": "create" }
}
```

Leave `op_type` out to take updated documents as well. A copy does not see deletes. Point the writers at Edgewit, run
it once more, and compare `_count` on both sides.

## When it fails

| Answer | Reason |
|---|---|
| 400 `[…] not allowlisted in reindex.remote.allowlist` | The host and port are not on the list, or the name leads to the node itself |
| 401 or 403 `status_exception` | The old cluster refused the login; `body=…` is its answer |
| 500 `http_host_connect_exception`, `unknown_host_exception` | Nothing answers at that address, or the name has none |
| 500 `s_s_l_exception` | The certificate is not signed by a known authority, or names another host |
| 500 `socket_timeout_exception` | An answer took longer than `socket_timeout` |
| 500 with `failures` | A shard of the old index could not be searched, and the copy stopped there; or the old cluster failed on the way and skipped documents, and the reason says how many came |

If the old cluster restarts, answers 429 or any 5xx during a copy, Edgewit asks for the same batch again, up to 15 times with longer and longer pauses,
about 22 minutes in all (32.0.0). `retries.search` in the answer counts them. To give up sooner:

```http
PUT /_cluster/settings
{ "persistent": { "reindex.remote.retry.max_count": 5 } }
```

The remote can be OpenSearch, Elasticsearch 7 or later, or another Edgewit. The tests use OpenSearch 3.10.1.

## Copy back to OpenSearch

The same request works the other way (7.4.0). List Edgewit in the `opensearch.yml` of the OpenSearch node:

```yaml
reindex.remote.allowlist: ["edge.example.com:9200"]
```

Then ask OpenSearch for the copy:

```bash
curl -X POST 'https://central.example.com:9200/_reindex?wait_for_completion=false' \
  -H 'content-type: application/json' -d '{
  "source": { "remote": { "host": "http://edge.example.com:9200" }, "index": "shop-1" },
  "dest": { "index": "shop-1" }
}'
```

Ids and routing are kept. If a shard of the Edgewit index is missing, the copy fails instead of leaving documents out.
To send new documents all the time, use a [forwarding rule](../forwarding/).
