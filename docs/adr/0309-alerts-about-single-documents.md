# 0309. Alerts about single documents

Status: accepted. Spec §5 (`_plugins/_alerting`). Extends ADR 0195.

## Context

A query-level monitor says "more than ten errors in five minutes". Somebody who watches sign-ins wants another answer: this
login, from this address, matched the rule for stolen keys. OpenSearch has the `doc_level_monitor` for it. It holds every new
document against up to 1000 named queries, keeps each match as a *finding*, and opens an alert for each document that a
trigger's condition picks. Security Analytics builds on it.

OpenSearch does this with a percolator: it copies the mappings of the watched index into a hidden index of queries, under
names made unique for each monitor, and percolates each new document there. It keeps those copies current when a mapping
changes.

## Decision

**A run searches the new documents.** For each shard of each index a monitor remembers the last `_seq_no` that it has seen. A run
searches the range after it, up to the highest `_seq_no` that the shard shows, with all queries as named clauses of one `bool`. The
answer names the queries that each document matched. No second index, no copied mappings, and a field added today can be
asked for at once.

**The first position is taken when the monitor is made.** Documents from before are old, and one written between saving and
the first run is found. A run without a saved monitor, and one with `dryrun`, look at all documents, as in OpenSearch.

**A monitor misses nothing and tells once.** Alerts, findings and new positions go into one `_bulk`, the positions last. A run
that fails keeps its positions, and the next one starts there again. A run tells of at most 10,000 documents and leaves the rest to
the next. An index that was deleted and made again under its name starts from its beginning: its documents are all new.

**Positions are in `.opendistro-alerting-config`,** the index where OpenSearch keeps them too, and not in the cluster's
metadata, which every node would have to write at every run.

**Findings are in `.opensearch-alerting-finding-history-<year>.<month>.01-1`,** hidden, and deleted by the month once the last is
older than 60 days, like alerts. A finding is written for each document that matches a query, with or without a trigger. It
names the document and does not hold it: `GET /_plugins/_alerting/findings/_search` reads the documents with the permissions
of who asks.

**Conditions are parsed when the monitor is saved.** `query[name=…]`, `query[id=…]` and `query[tag=…]` with `&&`, `||`, `!` and
parentheses, or `return true`. OpenSearch saves any text and fails at the first run; Edgewit refuses it, as it does for the
conditions of ADR 0195. Queries that cannot be parsed are refused for the same reason: OpenSearch saves them, and they match nothing.

**It runs as its user.** The search goes through the names in the monitor with the roles of the user who last wrote it. Fields and
documents hidden from that user are never matched.

**It needs every node.** An older node could not read such a monitor from the metadata, so writing one is a 400 until every
node runs Edgewit 23.5.0 or later.

## Differences from OpenSearch

- A query without a field, such as `error`, searches every field. In OpenSearch it finds nothing.
- With `return true`, a document that matches two queries is told once. OpenSearch can tell it twice.
- `!query[…]` alone picks among the documents that matched another query, as in OpenSearch: a document that matches no query is
  never looked at.
- `searchString` of the findings looks at the names of monitors, queries and tags, the index and the documents.
- The parts that belong to the percolator (`data_sources`, `delete_query_index_in_every_run`, `fan_out_enabled: false`) have no effect,
  and the first two are not shown.
- OpenSearch splits a run among the data nodes. In Edgewit the manager asks each shard for its new documents.

## Alternatives

- **The percolator** (ADR 0240). Edgewit has one, but it holds one document against many queries. Here a run holds many
  documents against at most 1000 queries that are known, which is an ordinary search over a small range of `_seq_no`.
- **The change feed** (ADR 0074). It gives every new document to the manager, which would then have to match them itself.
- **Matching at the write.** The alert would come sooner, and every write would pay for it, on machines where writes are what counts.
