# 0130. Data streams, derived from their backing indices

Status: accepted. Spec §4 (Data streams). Builds on ADR 0005 (the catalog), ADR 0110 (hidden indices) and ADR 0124
(the first write creates the index).

## Context

Newer log shippers write to data streams: one name that takes new documents only, over hidden indices
`.ds-<name>-000001`, `-000002` and so on. OpenSearch keeps them in the cluster state as objects of their own, each with
a list of its indices. Edgewit has one durable list, the catalog of indices, and every change of it is one commit.

## Decision

**A stream is what its backing indices say.** An index's metadata has an optional `data_stream`: the stream's name and
its timestamp field. The stream exists while an index names it, its indices are ordered by the number in their names,
the last one takes the writes, and its number is the stream's generation. There is no second object, so none can point
to an index that is gone, and creating or deleting a stream is one catalog commit. The newest backing index cannot be
deleted or closed alone, as in OpenSearch, so a stream never loses its generation.

**A name resolves like an alias of all backing indices** in searches, counts and most index APIs. Aliases (until
ADR 0159), closing and single-document reads leave streams out, with OpenSearch's odd errors for them. A write goes to the newest index, and
the answer names that index.

**What may be written is decided in one place** (`data_stream::check_write`): new documents through the stream, changes
of existing ones by the backing index's name. Each document has exactly one value in the timestamp field, a `date`.

**The first write creates the stream**, as it creates an index (ADR 0124): the matching template with `data_stream`
decides. A template that a stream needs cannot be deleted, nor changed so that the stream has none.

**`.ds-` is not reserved.** OpenSearch lets a user create an index `.ds-anything`, and so does Edgewit. Such an index
belongs to no stream, because only the metadata makes a backing index. No index of an older release changes.

**Older nodes.** The new field is optional, so an older release reads the cluster state and ignores it. It would also
drop it at its next write as the cluster manager. So a cluster refuses `data_stream` templates and streams until every
node runs a release that knows them. Going back to an older release turns the streams of a node into plain indices, with
every document.

**Snapshots** note each index's stream when the request selects the stream by its name, and a restore makes it a stream
again when its request does. Without that, both treat the backing indices as indices, as OpenSearch does. A restore
marks the indices once all their documents are back, through the cluster manager: a request to `PUT /_data_stream` with
a header that only nodes may send and that is removed from a client's.

**Security.** A permission, `dls`, `fls` or masks on a stream's name hold for its backing indices, by either name. The
stream APIs need `indices:admin/data_stream/{create,get,delete}` and `indices:monitor/data_stream/stats`.

**Rollover adds a backing index** with the next number, from the template as it is now, in one catalog commit. It takes
conditions and `dry_run`; the body may not name an index, settings, mappings or aliases, as in OpenSearch. The catalog
commits it only while the index the conditions were checked on is still the newest, so two rollovers at once add one
index.

**Index State Management** reads the stream from the index: `rollover` needs no `rollover_alias`, and an `ism_template`
matches a backing index by its stream's name. The newest backing index cannot be deleted by a policy either; that
action fails and is retried up to its `retry.count`.

**A write that meets a rollover follows it.** In a cluster, the node that takes a request picks the backing index from
its own copy of the state, which can be one rollover or one failover behind the node it asks. That node refuses with
"primary shard is not active" and has written nothing. The first node then looks for a newer place for up to 1 s and
sends the document there. `_bulk` resolves the stream's name again on each retry, not the index it found first. A write
that started before the rollover may end in the index that was the newest then, as in OpenSearch. How a primary is
chosen does not change.

## Consequences

- Listing streams reads the whole catalog: it holds hundreds of indices, not millions.
- A stream has no settings, metadata or order of its own. OpenSearch 3.10.1 has none either.
- Edgewit cannot tell a stream whose template was removed by hand from another: `GET` leaves out `template`, as
  OpenSearch does.
