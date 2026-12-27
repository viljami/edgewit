# 0396: The rate of a bulk job

- Date: 2026-12-27
- Changes: [ADR 0041](0041-tasks-api.md), [ADR 0098](0098-background-tasks-in-a-cluster.md)

## Context

`_reindex`, `_update_by_query` and `_delete_by_query` took `requests_per_second` and `scroll_size` and ignored them. A
job that was asked to be gentle ran at full speed, and nothing in the answer said so but `"requests_per_second": -1.0`.
`_rethrottle` and `DELETE /_tasks/{id}` were missing.

## Decision

- **A job waits after each batch**, as long as the batch should have taken at the rate: 1,000 documents at 500 a second
  are followed by two seconds. That is OpenSearch's count, with its limit of one hour for a wait. It also waits after the
  last batch, unless `max_docs` is reached.
- **`scroll_size` is the size of a batch**, 1,000 without it and at most `index.max_result_window`. Without it, a slow rate
  would write a thousand documents at once and then stand still.
- **`_rethrottle` changes the rate while the job runs.** A faster rate shortens the present wait in proportion; a slower one
  counts from the next batch. A cancel ends the wait at once.
- **The data nodes share the rate.** Each gets an equal part, in the foreground too, where the parts now run at the same time
  if a rate is given. `_rethrottle` of the parent task reaches every part within a quarter of a second.
- **A shutdown cancels the running jobs**, so that a node does not stay up for the rest of a wait.
- **`DELETE /_tasks/{id}` forgets a result** and refuses a task that still runs.

## Differences that stay

- A node with few of the documents finishes early and its share is not given to the others, so a job on uneven shards runs
  slower than its rate, never faster.
- `slices` still changes nothing, and the answer lists no slices.
- `NaN` is refused as a rate; OpenSearch takes it for no limit.

## Consequences

- A script that sends `requests_per_second` takes as long as it asks for. That is what it does on OpenSearch.
- A waiting job keeps one thread of the pool for blocking work, and the documents' ids in memory.
