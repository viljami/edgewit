# 0030. Sidecar ingestion: a `_bulk` contract and sidecars for NATS JetStream and Apache Iggy

Status: accepted; the sidecar is an example, not shipped. Spec §3 (D1, D2), §5 (`_bulk`), §9 M17. Builds on ADR 0007.

## Context

Milestone M17 asks for two things. First, a contract for anything that streams into `_bulk`: how big a batch should
be, what order holds, when to retry, how to make a retry safe, and how per-item errors and backpressure show. Second,
first-party sidecars that read NATS JetStream and Apache Iggy and write into `_bulk`, acknowledging a message to its
broker only after Edgewit acknowledged its document, so that every message arrives once, also when the sidecar or
Edgewit restarts in the middle of a stream.

Both brokers deliver at least once: a message whose acknowledgement was lost, or that was read but not acknowledged
before a crash, comes again. "Arrives once" therefore cannot come from the broker. It has to come from the write.

Edgewit already gives what the write needs. An acknowledged `_bulk` item is in the fsync'd WAL (D1) and survives
`kill -9` (D2). A `create` action with an `_id` that exists answers a per-item 409
`version_conflict_engine_exception` and changes nothing. `_bulk` reads its body in batches of 1000 operations or
4 MiB and reads on only after a batch is written (ADR 0007), so a slow Edgewit slows the sender through TCP flow
control; there is no 429. During recovery every document API answers 503 (D3).

## Decision

- **Idempotent writes: `create` with an `_id` derived from the message's place in the broker.** JetStream:
  `<stream>:<stream sequence>`. Iggy: `<stream>:<topic>:<partition>:<offset>`. A message delivered again gets the
  same `_id`, its `create` answers 409, and the sidecar counts that as delivered. Every document is written once and
  keeps `_version` 1, which is also how the e2e tests prove "once". `index` would also be idempotent, but a replay
  would overwrite a document a later writer changed, and the version would no longer show duplicates.
- **Acknowledge per message, after Edgewit's per-item answer.** A message is acknowledged to its broker only when
  its item answered 2xx or 409. JetStream acknowledges each message (explicit ack policy, durable pull consumer);
  Iggy stores the consumer's position in a partition after every message up to it is settled. JetStream
  delivers a message again when its ack does not come within 10 s, so the messages a killed sidecar held come back
  soon; while a batch waits for Edgewit, the sidecar sends JetStream progress acks to keep it from coming back
  meanwhile. A sidecar has one batch
  in flight, so ordering inside a JetStream stream or an Iggy partition is the order of the batch's items.
- **Sort every answer into delivered, retry or rejected.** Delivered: 2xx and 409. Retry: a connection error, a
  request-level 5xx or 429, a 401 or 403 (the operator fixes the token; dropping the data would be worse), and items
  with 404 `index_not_found_exception` (the index is created later; never created automatically, Q13), 429 or 5xx.
  Rejected: any other per-item 4xx (the document itself is wrong: a mapping error, a strict-mapping field), and a
  message that is not a JSON object. A request-level 400 or 413 is split in halves until the one message that causes
  it is rejected alone. Retries back off exponentially, from 100 ms to 30 s, and never give up: the broker keeps the
  messages meanwhile, which is the backpressure towards the producers. A rejected message is logged with its `_id`
  and reason and acknowledged (JetStream: `Term`, so it is not delivered again). A dead-letter index is a later
  milestone.
- **Batches fit one Edgewit batch.** By default a sidecar sends at most 500 messages and 4 MiB of documents per
  request, below `_bulk`'s 1000 operations and 4 MiB, so a request is one WAL append and one fsync per index. A
  bulk interrupted after its first batch keeps the batches before it (ADR 0007's divergence); the deterministic
  `_id`s make sending all of it again safe.
- **One binary, two sources, kept as an example and not shipped.** `crates/edgewit-sidecar` builds
  `edgewit-sidecar`, with the subcommands `nats` and `iggy` sharing the batching, the `_bulk` client and the retries,
  configured by environment variables only (secrets also from files, spec §6). It is excluded from the workspace: CI
  does not build or test it, `cargo deny` does not see its dependencies, and the Edgewit image does not contain it.
  A sidecar shipped in the image would be an interface to keep compatible; until one is wanted, the crate shows what
  the contract makes possible and is a starting point. Shipping it later means a workspace member again and an image
  of its own, built and published per architecture by a CI job.
- **Clients:** `async-nats` with only `jetstream` and `ring`; the official `iggy` SDK over TCP, its binary protocol,
  pinned to the release that matches the Iggy server the e2e tests run (SDK 0.12.0, server 0.10.0). Iggy's HTTP API
  was considered to avoid the SDK's dependencies, but it cannot join a consumer group, its polling endpoints change
  between releases, and the SDK is what Iggy supports. The sidecar talks plain HTTP/1.1 to Edgewit (hyper, as
  `edgewit-cluster` does), with an optional bearer token; HTTPS to Edgewit is a later milestone.
- **Shutdown:** on SIGTERM or SIGINT the sidecar finishes the batch in flight, acknowledges what Edgewit
  acknowledged, and exits 0. Anything not acknowledged is delivered again after a restart.

## Consequences

- At-least-once brokers plus idempotent `create`s give exactly-once documents, also across a `kill -9` of the
  sidecar or of Edgewit. The price is that a document written through a sidecar cannot later be replaced by the same
  sidecar: a message that should change a document must carry another `_id`, or go through `_update` by another
  writer.
- `_id`s depend on the broker position. Recreating a JetStream stream, or an Iggy topic, under the same name
  restarts the positions, and the new messages would be taken as duplicates of the old documents. The contract says
  to write a recreated stream into a new index (or a rollover alias's new index).
- The contract is what Edgewit supports; the sidecar is not. Being outside CI, it can fall behind its brokers'
  releases or Edgewit's.
- Its own tests (`crates/edgewit-sidecar/tests/e2e`, run by hand) start a real NATS server with JetStream, a real
  Iggy server (with `seccomp=unconfined`, which Iggy's io_uring needs) and an Edgewit container from `EDGEWIT_IMAGE`,
  run the sidecar as a local process, and kill the sidecar and Edgewit in the middle of a stream.
