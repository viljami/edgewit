# 0104. Index settings accepted with no effect

Status: accepted. Spec §4 (index settings).

## Context

Edgewit refuses a setting it does not implement, so that nobody relies on something that does not happen. The default
templates of log shippers then fail as a whole over a setting that only tunes how OpenSearch stores its files. The
default templates of Logstash's OpenSearch output, Data Prepper, Fluent Bit (which sends none) and OpenSearch Dashboards
were run against OpenSearch 3.10.1 and Edgewit 3.47.0. Edgewit refused these settings of theirs:

| Setting | Sent by |
|---|---|
| `index.translog.durability: async`, `index.translog.sync_interval: 1s` | Data Prepper's time series template |
| `index.append_only.enabled: false` | Data Prepper's span template |
| `index.mapping.total_fields.limit: 10000` | Logstash's ECS templates |

`index.codec`, `index.number_of_routing_shards` and `index.priority` are common in templates written by hand.

## Decision

- **Six settings are accepted with no effect:** `codec`, `translog.durability`, `translog.sync_interval`,
  `number_of_routing_shards`, `priority` and `append_only.enabled: false`. A setting is on this list only when it cannot
  change what a request answers, and each is named on the compatibility page.
- **Values are checked as OpenSearch checks them,** with its errors, and the settings fixed at creation there are
  fixed here. They are stored as given and shown by `GET /{index}`, `_settings` and templates.
- **They are kept in one map** (`without_effect`) in the index's stored settings. An index without them is stored
  as before; an older release ignores the map.
- **`append_only.enabled: true` is refused,** because in OpenSearch it refuses updates and deletes.
- **Settings that do change answers are not on the list.** `index.hidden` keeps an index out of wildcards, so it
  is implemented for real, on its own. `index.mapping.total_fields.limit` arrives with the mapping limits.
- **`number_of_routing_shards` left the list** (since vNEXT): it places documents, and does so now (ADR 0097).

## Consequences

- Data Prepper's templates apply unchanged. Logstash's ECS templates still wait for the mapping limits.
- **Documented divergences.** Every write is synced before it is acknowledged, so `async` loses nothing and gains
  nothing. Documents of indices created before vNEXT are placed by the default number of routing shards, whatever the
  setting says.
