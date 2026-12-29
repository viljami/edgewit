# 0457: A limit for all that is in memory

- Date: 2026-12-29
- Changes: [ADR 0103](0103-request-memory-limit.md)

## Context

A node counted what its searches keep and what its document writes bring, each with a limit. It did not count the bodies of other requests: ten clients
that each send a search of 90 MB took 900 MB before a word of them was read, on a device that may have 512. What was kept of segments for the searches after
took its room away from the searches themselves.

OpenSearch 3.10.1 has four circuit breakers: `request`, `fielddata`, `in_flight_requests`, and `parent` over them.

## Decision

- **`network.breaker.inflight_requests.limit` (100%) with `….overhead` (2.0) counts the bodies of all requests** that a node works on, each twice, because a body
  is kept as sent and as read. It counts from the `Content-Length`, before a byte is read, or as chunks arrive. Past the limit the answer is OpenSearch's 429
  `circuit_breaking_exception`, `data for [<http_request>]`.
- **What is refused is never counted** (added in 33.1.0). It was, until its refusal was written, and a small request in that moment was refused with it.
- **Some requests are never refused,** as in OpenSearch: health, state, statistics, tasks and their cancellation, clearing caches, and `_cluster/settings`. So a limit that
  is too low can be undone.
- **`indices.breaker.fielddata.limit` (40%) with `….overhead` (1.03) counts what is kept of segments** for the searches after: the words of `fielddata` and the
  places of nested objects. These caches end at this limit and fail no search.
- **`indices.breaker.request.overhead` (1.0)** weighs what searches keep.
- **`indices.breaker.total.limit` (70%) is the limit of the three together,** `parent` in the answers.
- **The parent adds up what the others count.** OpenSearch does so with `indices.breaker.total.use_real_memory: false`, where 70% is its default too. By default it reads the size of
  its heap and refuses at 95%. The memory of this process also has pages of files that Linux takes back when it needs them, and memory that the allocator
  has not returned yet, so a limit on it would refuse requests that have room.
- **`-1` is no limit,** also for the parent, where OpenSearch refuses everything.

## Left out

- `indices.breaker.*.type` and `use_real_memory`, which are read when a node starts.
- The breakers of plugins (`neural_search`).
- Requests between nodes. A body counts on the node that the client asked.
- The endless body of `_bulk/stream`, of which a node has one batch at a time.

## Consequences

- By default the bodies of all requests may take half the memory. With 512 MB and bodies of up to 100 MB, the third large one at once is a 429.
- Searches and bodies together end at 70%, also when each is below its own limit.
