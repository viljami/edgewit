# 0295. The document of an update

Status: accepted. Spec §5 (documents). Follows ADR 0007 and 0105.

## Context

An update answers with the document it leaves, as `get`, when `_source` asks for it. That saves a client the read after each write. Edgewit knew `_source` in the URL of `_update` alone: in the body it was an unknown field, and `_bulk` refused it everywhere.

## Decision

- **`_source` is read in the body of `_update`,** and in `_bulk` on the action line, in the update and in the URL. In `_update` the body counts before the URL; in `_bulk` the action line counts first, then the URL, then the update itself. OpenSearch's shapes and errors, with their places, are those of a search.
- **The document is kept when the update is made,** not read again after it. Two updates of one document in one `_bulk` each show their own, and another client's write in between cannot show up under the wrong `_seq_no`. The answer costs no second read.
- `_source: false` leaves `get` out, also in the URL, where Edgewit had answered a `get` without a document.
- In a cluster the node with the shard makes the answer from the same lines, so nothing changes between nodes.

## Consequences

- A user whose roles hide fields or documents still cannot update, as in OpenSearch, so `get` shows nothing that a read would hide.
