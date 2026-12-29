# 0466: A request cache

- Date: 2026-12-29

## Context

A dashboard asks for the same counts and aggregations each time it is opened, and by each person who opens it. OpenSearch keeps what each shard found for
such a request, and gives it again until the shard has other documents to show. Edgewit ran the search every time, and answered `index.requests.cache.enable` and
`request_cache` with nothing (ADR 0285).

## Decision

- **Each shard copy keeps what it found**, before the parts of the shards are joined: the count, the hits and the state of each aggregation. A request over ten indices
  runs again only on those that changed.
- **The rules are OpenSearch's.** A search with `size: 0` and a `_count` are kept. `request_cache=true` keeps one with hits too, `false` keeps none, and
  `index.requests.cache.enable: false` turns it off for an index whose requests do not ask. `indices.requests.cache.enabled` turns it off everywhere, and
  `indices.requests.cache.maximum_cacheable_size` keeps answers with as many hits.
- **An answer holds while the shard has the same segments, mapping and index settings.** A refresh that shows a change ends it, one without a change does not.
- **Two requests are the same when all of them is**, once read: the order of keys and white space do not count. No hash stands for it, so two requests can never be mistaken for each
  other. The limits that the cluster sets for queries are a part of the question, or an
  answer from before would pass them by.
- **What is right only once is never kept:** an answer that read `now` or a random number, one that ran out of time, one of a scroll, a point in time or
  `dfs_query_then_fetch` over several shards, a profile and a hybrid search.
- **What a user with restricted documents or fields sees is never kept,** nor answered from what others left.
- **The cache of a node has 1% of its memory** (`indices.requests.cache.size`, a percentage or a size, read at start). The answer that was not asked for the
  longest goes first.
- **`_cache/clear` empties it:** with `request=true`, or when it names no cache.
- **`_stats`, `_cat` and `_nodes/stats` count** hits, misses, evictions and bytes, in the fields that ADR 0465 left at zero.
- **Between nodes the choice travels in a header,** so nodes of the version before understand each other's searches, and decide without it.

## Left out

- `indices.requests.cache.expire`, the disk tier, and the settings of its cleaner (`indices.requests.cache.cleanup.*`): an answer whose segments are gone is dropped when
  the request comes again, or when others need the room.
- Two equal requests at the same moment both search, where OpenSearch lets the second wait for the first.

## Consequences

- An index that takes writes all the time and refreshes each second gains little. One that rests, such as yesterday's logs, answers its dashboards from memory.
- A search that is answered from the cache still counts as a search in `_stats`, as in OpenSearch.
