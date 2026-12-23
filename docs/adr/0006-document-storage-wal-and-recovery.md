# 0006. Document storage: one tantivy index and one WAL per index, refresh as commit, recovery before documents

Status: accepted (M3). Spec §3 D1–D6, §4 (`_source`, `_id`, `_version`, `_seq_no`), §5 document routes, §6
`writer_memory_mb`, Q14.

## Decision

- **Where it lives.** Storage, the WAL, recovery, document validation and the `_update` merge live in `edgewit-core`
  (no HTTP), in an `Engine` that owns the `Catalog` (ADR 0005) and one `Shard` per index. `edgewit` routes, checks
  query parameters and renders OpenSearch's response shapes. Handlers call the engine in `spawn_blocking`.
- **Layout.** Each index has a directory `<data_dir>/indices/<uuid>/` holding `tantivy/` (the tantivy index) and
  `wal/` (WAL segments `<generation>.wal`, 20-digit zero-padded). The uuid, not the name, names it, so deleting and
  recreating a name never meets old files. Create makes the directory before the catalog commit; delete removes it
  after. Startup removes any directory under `indices/` that the catalog does not name (a crash between the two
  steps), and logs it.
- **tantivy schema is fixed** and the same for every index: `_id` (raw string, indexed, stored), `_source` (stored
  bytes: the document as the client sent it), `_version` and `_seq_no` (stored `u64`). It never depends on the
  mapping, so `PUT /{index}/_mapping` never touches tantivy. Search (M5) will add the mapped fields as one tantivy
  JSON field, still fixed. The writer gets `writer_memory_mb` and one indexing thread (edge hardware). It exists
  only from the first write after a commit until that commit, which also waits for its merges: a writer holds
  threads, and an idle index must cost no more than its open files.
- **Validation before anything is written.** Core checks the body (a JSON object), every field against the mapping
  (`strict` refuses an unmapped field with `strict_dynamic_mapping_exception`; `false` keeps it in `_source` only) and
  every value against its field type, with OpenSearch's errors as the oracle records them. A refused document
  changes nothing: no `_seq_no` is used.
- **Write path (D1).** A shard serializes writes with one `Mutex`. Under it, a write resolves the current version
  (live map, then tombstones, then the tantivy searcher), assigns `_version` and the next `_seq_no`, appends one WAL
  record, **fsyncs the WAL**, then applies the operation to the tantivy writer and the live map. The response is sent
  after the lock is released. A failed append or fsync fails the request with nothing applied. Group commit is not
  built yet: D1 allows it, and `_bulk` (M4) gets the same effect by appending a whole batch under one fsync.
- **WAL record (D4).** `len: u32 LE`, `crc32(payload): u32 LE`, then `payload`: JSON
  `{"seq_no", "op": "index"|"delete", "id", "version", "source"?}`. Reading stops at the first record that is short or
  whose CRC does not match. That tail was never acknowledged (it was not fsynced when the response would have gone
  out), so recovery truncates the file there and logs a warning with the path and the byte offset.
- **Real-time GET (D6).** The live map holds every document written since the last commit (`id` to its source,
  version and seq_no, or a delete). GET looks there first, then in the tantivy searcher. Deletes also leave a
  tombstone (`id` to version) for 60 s, OpenSearch's `index.gc_deletes`, so re-indexing a deleted id continues its
  version as OpenSearch does.
- **Refresh is a tantivy commit.** tantivy readers see only committed segments, so a refresh commits (tantivy fsyncs
  it) with the last applied `_seq_no` as the commit payload, reloads the reader, clears the live map, starts a new WAL
  generation and only then deletes the older ones (D5). A scheduler refreshes every index whose
  `refresh_interval` (default `1s`) has passed and that has changes. `?refresh=true` refreshes before the response and
  adds `"forced_refresh": true`; `?refresh=wait_for` also refreshes before the response, without the flag: same
  guarantee, no waiting. `refresh_interval: -1` disables the scheduler for that index, but a WAL past 64 MiB still
  commits, so replay time and the live map stay bounded.
- **Searches take no shard lock (issue #329).** A write holds the lock while it syncs the WAL, a refresh while it
  commits. A search reads the last commit through a view that shares tantivy's reader, and leaves the index's mappings
  beside the lock, where the next write picks them up. On a disk with 50 ms syncs, with 8 writers, the median search went
  from 2.3 s to 1.5 ms. A real-time `GET` still takes the lock, because it answers with the write before it.
- **Recovery (D2, D3).** `main` opens the catalog, binds, then recovers every index in a blocking task. Until it
  ends, `GET /_cluster/health` reports `red` and every document route (and `_refresh`) answers 503
  `cluster_block_exception` ("blocked by: [SERVICE_UNAVAILABLE/1/state not recovered / initialized];"), OpenSearch's
  answer before its state is recovered. Index APIs work: a shard opens on first use, and only while the catalog still
  names its index. Recovery opens only indices whose WAL holds records; the rest open on first use. Per index: open
  tantivy, read the commit payload, replay in order
  every WAL record with a higher `_seq_no` (idempotent, so a crash during recovery is harmless), commit, delete the
  replayed segments. The next `_seq_no` continues from the highest one seen.
- **Graceful shutdown (Q14).** After the server stops serving (C8: in-flight requests done or 5 s), Edgewit commits
  every index with changes and deletes their WAL segments, then exits 0. The next start replays nothing. `kill -9`
  skips this and is covered by the WAL.
- **Versions and sequence numbers.** `_version` counts per document from 1. `_seq_no` is per index from 0, and every
  operation that changes or deletes a document takes one, as OpenSearch does, including a delete of a missing
  document (404, `result: not_found`). `_primary_term` is always 1. A noop `_update` takes none.
- **Errors** follow the oracle's `type`, `reason`, `root_cause`, `index`, `index_uuid` and `shard`. Edgewit does not
  send `caused_by`: OpenSearch fills it with its JVM JSON parser's own messages (Jackson), which are not part of the
  API. The compat transcripts compare everything else. `_update` positions (`[1:22]`) are 1-based line and column,
  as OpenSearch reports them.
- **Ids.** A client id is any string of 1 to 512 bytes. A generated id is 20 characters of URL-safe base64 from
  15 bytes: 6 bytes of the current time in milliseconds and 9 random bytes, so ids from one node sort by time like
  OpenSearch's. `Location` encodes the id like Java's `URLEncoder` (a space is `+`), as OpenSearch does.
- **Image size.** tantivy (with `mmap` and `lz4-compression` only) grows the release binary from about 7.2 MB to
  11 MB. It is the engine the spec builds on (§1, §5 aggregations), so the growth is expected (C3).

- **`/_refresh` without an index** (added in 2.0.0-alpha.33) refreshes every index, like `/_all/_refresh`. A search
  or refresh over several indices skips an index deleted between resolving the names and opening or committing its
  shard, as if it had been deleted before the request; before, a concurrent delete failed the whole request with 404.

## Rejected

- tantivy's own commit as the only durability (no WAL): a commit per acknowledged write costs a segment and several
  fsyncs each, and tantivy merges would not keep up on SD cards.
- A schema built from the mapping: tantivy schemas cannot change, so `PUT _mapping` would need a reindex.
- Storing `_source` outside tantivy (a separate key-value store): a second store to keep consistent, for no M3 gain.
- Recovery before binding: clients and health checks would see connection refused instead of `red` and 503 (D3).
- An NRT reader without commit: tantivy has none; the live map gives real-time GET, and a 1 s commit gives search
  visibility.
