# 0330. The memory of SQL's and PPL's groups

Status: accepted. Spec §5. Continues ADR 0103 and 0239.

## Context

A `GROUP BY` runs as many small searches, each within the memory limit of ADR 0103. What they find is put together on the node that is asked, and nothing counted that. `SELECT k, count(*) ... GROUP BY k` on a field with a value for each document kept all of them, each three times, and could take the node down although every single search was small. The same held for `count(DISTINCT upper(k))`, `percentile(n * 2, 50)` and PPL's `values`.

OpenSearch's SQL plugin has a setting of its own for this, `plugins.query.memory_limit`, 85% of the heap, and answers "insufficient resources".

## Decision

- **One limit.** A statement counts towards `indices.breaker.request.limit`, together with the searches that run. No setting is added.
- **What counts:** each group with its keys and its place, what an aggregate keeps for it (each distinct value, a percentile's digest, the texts of `list` and `values`), the finished rows, and the answer until it is written. The sizes are estimates, as in ADR 0103.
- **Counted by steps of 64 KiB,** in what the statement holds itself (`sql::memory::Kept`) and not on a thread: a statement waits for its searches in between and goes on on another thread. It is given back when the statement ends, however it ends.
- **Past the limit** the statement is a 429 `CircuitBreakingException` that names `GROUP BY` or `stats`. When the next search is what does not fit, the statement answers that search's error.
- A search that fails while its parts are put together has no root cause. SQL and PPL answered it with an empty reason, and now with what caused it.

## Consequences

- `LIMIT` does not help: all groups are found before the first is known. A condition, or fewer fields in the `GROUP BY`, does.
- Groups that fit are as fast as before: an addition for each group and each value kept.
- **Documented divergence.** The setting, the status and the text of the error are those of OpenSearch's searches, not of its SQL plugin.
