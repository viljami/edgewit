# 0082. Compact generated ids and a zstd document store

Status: accepted. Spec §3 (storage), §4 (`_id`). First of three milestones of "smaller on disk, faster `_bulk`".

## Context

The three-way comparison of 2026-12-19 loaded the 2.7M `http_logs` documents into 252 MiB on Edgewit, 179 MiB on
OpenSearch. tantivy's space usage of the same load, reproduced on a 4-core amd64 container (256 MiB):

| part | MiB |
|---|---:|
| stored documents (`_source`, `_id`, `_version`, `_seq_no`), LZ4 in 16 KiB blocks | 139.9 |
| `_id` term dictionary | 53.0 |
| `_id` postings and field norms | 10.1 |
| everything else (`_fields`, `_text`, `_norms`) | 53 |

A generated id was 6 bytes of time and 9 random bytes. Random bytes cannot be compressed: the term dictionary kept
about 20 bytes per document, and the stored ids added as many to the document store. OpenSearch's generated ids are
time, sequence and node, so neighbours share most of their bytes and Lucene stores them in a few.

## Decision

- **Document ids from time, process and counter.** A document indexed without an `_id` (`_bulk`, `POST /{index}/_doc`,
  in a cluster too) gets `id::document()`: 15 bytes, still 20 characters of URL-safe base64, from 6 bytes of the time
  in milliseconds, 5 random bytes drawn once per process, and a 4-byte counter. Their bytes sort by time and then by
  the order they were made. Two nodes draw different process bytes, and the counter keeps ids of one millisecond
  apart. The format is not part of the API: OpenSearch documents its ids only as unique strings.
- **Uuids stay random.** Cluster, node, snapshot and task uuids keep `id::generate()`, with 9 random bytes, so
  they cannot be guessed.
- **No field norms on `_id`.** `_id` is matched, never scored by its length, so new indices drop its norms (1 byte
  per document).
- **zstd for the document store.** New indices compress stored documents with zstd level 3 in 16 KiB blocks
  (tantivy's `zstd-compression` feature). Blocks stay 16 KiB because a hit reads one block: 64 KiB blocks saved
  another 15 MiB but made sorted searches about 2 ms slower in the comparison.
- **Existing indices keep working.** An index's settings live in its `meta.json`, so an index made before keeps LZ4
  for its new segments, and every segment records its own compressor. Old ids keep their old form; only new ids are
  compact.

## Measured

`http_logs`, 2.7M documents, 4 `_bulk` clients of 5,000, Edgewit on 2 CPUs of a 4-core amd64 container, one run each:

| build | disk MiB | `_id` term dictionary MiB | stored documents MiB |
|---|---:|---:|---:|
| before | 256 | 53.0 | 139.9 |
| compact ids, LZ4 | 178 | 4.9 | 112.1 |
| compact ids, zstd 16 KiB | 138 | 4.9 | 73.3 |

Search latencies of the comparison stayed within run-to-run noise. The binary grows by about 0.7 MB (zstd).

## Rejected

- **zstd in 64 KiB blocks:** smaller, but slower sorted searches (above).
- **Not storing `_source`** and rebuilding it from indexed values (OpenSearch's derived source): the largest saving,
  but `_source` would no longer be the document as the client sent it, which the spec requires.
- **Ids as raw bytes in the term dictionary** instead of base64: with compact ids the dictionary is already 5 MiB,
  and every reader of `_id` would change.
