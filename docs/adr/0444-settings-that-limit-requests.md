# 0444: 27 cluster settings that limit requests and give indices their defaults

- Date: 2026-12-28
- Changes: [ADR 0034](0034-scroll-and-point-in-time.md), [ADR 0133](0133-settings-that-protect-a-cluster.md), [ADR 0286](0286-slow-logs.md)

## Context

OpenSearch 3.10.1 with its bundled plugins lists 1,072 settings. Edgewit did not know 1,005 of them, of which 591 can be changed while OpenSearch runs. It refuses them with a 400,
which is honest but leaves an operator without the tool. Most of the rest tune parts that Edgewit does not have: thread pools of plugins, recovery, remote store, caches.

The ones that a client notices come first: they decide whether a request is answered, or what a new index looks like.

## Decision

- **27 settings work as in OpenSearch**, with its checks, its defaults and its texts; the list is in the [spec](../spec.md). Each was tried on both servers with 11 values, and
  each limit at, below and past its edge.
- **Query strings have a size from the start**: 32,000 characters and 200 brackets, OpenSearch's defaults. This breaks clients that send longer ones, so it is a new major
  version. Leaving the default open would have made Edgewit take what OpenSearch refuses, which is what the settings are for.
- **The depth is at most 400.** The reader calls itself for each bracket. 1,000 of them overflow the stack of a thread in a debug build, and an overflow ends the process.
  OpenSearch has no upper limit and fails with a stack overflow of its own.
- **The limits are kept for the whole process** and set wherever a node learns of new settings, like `search.max_buckets`. A search reads them without a lock on the settings.
- **`cluster.blocks.create_index` stops one request, `PUT /{index}`.** Its name promises more, but in OpenSearch a write to a missing index, a rollover, a resize and a data stream
  pass it, so they do here. `action.auto_create_index: false` stops the writes.
- **`search.default_keep_alive` only bounds the two maxima.** In OpenSearch it is also the life of a context that names none; Edgewit keeps no such contexts.
- **The slow log of requests** takes the searches that the [query insights](0412-the-top-searches.md) see: each `_search`, `_count` and item of `_msearch`, once, on the node that was asked.

## Differences that stay

- Scrolls and points in time are counted on the node that keeps them, as in OpenSearch, but Edgewit keeps one context for all shards of a request where OpenSearch keeps one for
  each. The same number therefore allows more of them.
- `phase_took_millis` gives all the time to `query` (ADR 0358), and `source` is the body as the client sent it.
