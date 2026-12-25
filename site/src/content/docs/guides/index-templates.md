---
title: Templates for new indices
description: Give every new index the right settings and mappings by its name, and see what it would get before it exists.
---

A service writes its logs to a new index every month. A template gives each of them the same settings, mappings and aliases:

```sh
curl -X PUT localhost:9200/_component_template/one-shard -H 'Content-Type: application/json' -d '{
  "template": { "settings": { "refresh_interval": "10s", "number_of_shards": 1 } }
}'

curl -X PUT localhost:9200/_index_template/logs -H 'Content-Type: application/json' -d '{
  "index_patterns": ["logs-*"],
  "priority": 10,
  "composed_of": ["one-shard"],
  "template": {
    "mappings": { "properties": { "at": { "type": "date" }, "level": { "type": "keyword" } } },
    "aliases": { "all-logs": {} }
  }
}'
```

- **One template counts:** the matching one with the highest `priority`.
- **`composed_of`** lists component templates, parts that several templates share. Later ones go over earlier ones, and the template's own `template` over them all.
- **The request that creates the index** goes over the template.
- **`{index}` in the name of an alias** is the name of the index: `{index}-search` on `logs-2026-12` is `logs-2026-12-search`.

A template changes nothing in an index that exists.

## Try it first

`_simulate_index` answers what an index of a name would get, and makes none:

```sh
curl -X POST localhost:9200/_index_template/_simulate_index/logs-2026-12
```

```json
{
  "template": {
    "settings": { "index": { "number_of_shards": "1", "refresh_interval": "10s" } },
    "mappings": { "properties": { "at": { "type": "date" }, "level": { "type": "keyword" } } },
    "aliases": { "all-logs": {} }
  },
  "overlapping": []
}
```

With a template in the body, it answers as if that one were stored. A shop needs more shards, and forgets the rest:

```sh
curl -X POST localhost:9200/_index_template/_simulate_index/logs-shop-2026 -H 'Content-Type: application/json' -d '{
  "index_patterns": ["logs-shop-*"],
  "priority": 20,
  "template": { "settings": { "number_of_shards": 3 } }
}'
```

```json
{
  "template": { "settings": { "index": { "number_of_shards": "3" } }, "aliases": {} },
  "overlapping": [ { "name": "logs", "index_patterns": ["logs-*"] } ]
}
```

The mappings are gone, because `logs` gives nothing now: it is only in `overlapping`, the templates that match some of the same names. `"composed_of": ["one-shard"]` and the mappings have to be repeated,
or moved to a component template.

`POST /_index_template/_simulate/logs` answers for a stored template, and `POST /_index_template/_simulate` for the one in the body.
