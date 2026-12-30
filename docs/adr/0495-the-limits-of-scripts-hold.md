# 0495: The limits of scripts hold for a whole search

- Date: 2026-12-30
- Changes: [ADR 0103](0103-request-memory-limit.md), whose limit was a part of the machine's or the container's memory, and [ADR 0489](0489-scripts-in-aggregations.md), which weighed states less often

## Context

A red team tested scripts in searches (ADR 0488) and aggregations (ADR 0489) of 36.2.0 and found two ways around their limits:

- The `state` of a `scripted_metric` grew by 1 MB with each document. A node whose process may have 2 GB (`ulimit`, `LimitDATA=`) stopped, since the circuit breaker's 60% were of the machine's
  memory. Looking closer, three more things were missing from the count: what the state grew by since it was last weighed, up to as much again; what a script keeps in `params`; and the room that
  lists and maps have for more entries, which makes a map of numbers three times as large as its numbers.
- `script_score` and `function_score` ran on for every match once the `timeout` of the search was over. Their results were not taken any more, but a client waited 25 s with a `timeout` of 2 s.

## Decision

- **The memory of the node is the least of the machine's, the control group's and half of the process's limit** (`Max data size` and `Max address space` of `/proc/self/limits`). Half, because these
  limits also count what the allocator has reserved: with all of it, a search that followed another one past the breaker still stopped the node. Every limit in percent follows.
- **A state is weighed when it may have grown by an eighth**, not when it may have doubled, together with the `params` that its scripts can change. Weighing walks over a state about nine times while it
  grows, whatever its size.
- **A value weighs what it takes**: also the room that a list or a map has left, and the table of a map.
- **A list that is full moves to a place of twice the size**, and needs both until then. A state whose largest list, map or text could not do that within the limit ends the search before it tries.
- **`states` count as they are put together** for the `reduce_script`.
- **No script scores a document once the search is late.** Its score is 0, and nobody takes the document.
- **Hits are scored again (`rescore`) in the time that is left to show them** (ADR 0115): half the `timeout`, half a second at least. Hits that this time does not reach keep their score.

## Consequences

A `scripted_metric` that came close to `indices.breaker.request.limit` before is a 429 `circuit_breaking_exception` earlier now. The limit can be raised.
