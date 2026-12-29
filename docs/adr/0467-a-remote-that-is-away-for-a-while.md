# 0467: A remote that is away for a while

- Date: 2026-12-29

## Context

A copy from another cluster (ADR 0136) can run for hours. Edgewit asked again only when the remote answered 429, so one restart of the remote or of a proxy
before it ended the copy. OpenSearch asks again after more failures, and has two settings for it.

## Decision

- **A search or a batch is asked again after 429, any status from 500 on and a refused connection,** as OpenSearch 3.10.1 does. A 400 or a wrong login ends
  the copy at once.
- **`GET /`, the first request, is asked once,** as in OpenSearch, so a wrong address is told right away.
- **`reindex.remote.retry.max_count`** (1 to 100, default 15) counts for each batch, and **`reindex.remote.retry.initial_backoff`** (`50ms` to `5000ms`, default
  `500ms`) is the first pause. Later ones grow by OpenSearch's formula, up to 12 minutes with the defaults. A copy uses the settings from when it started.
- **A cancelled copy does not sleep on:** a pause looks once a second.
- **A skipped batch is a failure.** A remote that read a batch and then failed to send it, say because a proxy gave up with a 504, goes on with the next one. After
  a batch was asked again, the documents that came are compared with the total of the remote's answer; if some are missing, the answer has them in `failures`
  with status 500. OpenSearch has no such check.

## Consequences

- A copy waits longer before it fails when the remote stays away: about 22 minutes with the defaults. `max_count: 1` tells sooner.
- A connection that breaks in the middle of an answer still ends the copy, since the batch is lost.
