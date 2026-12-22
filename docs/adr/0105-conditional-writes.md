# 0105. Conditional writes and the primary term

Status: accepted. Spec §4 (`_primary_term`), §5 (document APIs).

## Context

OpenSearch clients use optimistic concurrency: a write carries the `_seq_no` and `_primary_term` its reader saw, as
`if_seq_no` and `if_primary_term`, and is refused with a 409 when the document has changed. Edgewit refused both
parameters, and showed `_primary_term: 1` for every document, also after a failover.

The term matters after a failover. A new primary goes on counting from the operations it has, so a `_seq_no` an
isolated old primary gave to a write that was never acknowledged can be given again to another write. The pair of
both numbers names one write; the `_seq_no` alone does not.

The cluster state already has each shard's primary term (`Copies.term`): 1 for the first primary, one more each time
another copy takes over. The documents, the WAL and the node messages do not have a term.

## Decision

- **A condition is checked where the write is decided,** under the shard lock, against the document as the last
  write left it, including earlier actions of the same `_bulk`. What the write itself would be refused for comes
  first, as in OpenSearch: a missing document of an `_update` is a 404, not a 409.
- **A document's `_primary_term` is its shard's present term.** Every read, search hit and write answer shows it, and
  conditions compare with it. The engine asks for it through one trait (`PrimaryTerms`), which the server implements
  over the cluster state; a single node's terms are 1. Nothing new is stored or sent between nodes.
- **`retry_on_conflict` is read, checked and needs no code.** An `_update` reads and writes its document under the
  shard lock, so an update without a condition cannot conflict. OpenSearch refuses retries on a conditional update,
  and so does Edgewit.
- **Parameters are accepted only where OpenSearch accepts them:** not on the `_bulk` URL, and `retry_on_conflict`
  only on `_update` and in `_bulk` action lines.

## Alternatives

Storing the term with each document, as OpenSearch does, would change the WAL, the stored documents and the messages
between nodes, and an older release could not read them. It would save one retry after a failover.

## Consequences

- **Documented divergence.** After a failover or a move of the primary, a condition read before it conflicts once,
  though the document may not have changed. The client reads it again, as it does for any 409. The other way
  round, a condition that should fail and does not, cannot happen: a term never comes back.
- ADR 0023 and ADR 0024 named `_primary_term: 1` in write answers as a divergence; that no longer holds.
