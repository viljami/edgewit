# 0400: Existing indices move into and out of data streams

- Date: 2026-12-27
- Changes: [ADR 0130](0130-data-streams.md)

## Context

An index that existed before its data stream could only share an alias with it (ADR 0159). OpenSearch's
`POST /_data_stream/_modify` puts such an index into the stream, and takes one out so that it can be deleted or kept alone.

## Decision

- **The actions `add_backing_index` and `remove_backing_index` happen together or not at all**, in one change of the
  catalog, with OpenSearch's checks and texts: the stream and the index exist, the index has the stream's timestamp field as a
  date and belongs to no other stream, and the index that takes the writes does not leave.
- **An index keeps its name.** A backing index was known by its name `.ds-<stream>-<number>`; now it is known by the stream in
  its record. Those with names of their own come first, in the order of their names, and never take the stream's writes.
- **Joining hides the index, leaving shows it**, as in OpenSearch (`index.hidden`). An index that left can be deleted.
- **A role needs `indices:admin/data_stream/modify`** on every stream and every index that the actions name, as in OpenSearch.
- **A restore puts an index back into its stream** when it keeps its name.
- **In a cluster every node must run 25.5.0 first.** An older node would not find an index with a name of its own in its stream.

## Differences that stay

- An action without a verb, `{}`, is a 400 with a reason; OpenSearch answers 500 with a `null_pointer_exception`.
- An index that joined shows `_data_stream_timestamp` in its mapping, as every other backing index does. OpenSearch leaves it out.
