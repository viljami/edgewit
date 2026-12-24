# 0187. Vector search: every vector is compared

Status: accepted. Spec §4 (mappings) and §5 (search).

## Context

OpenSearch's k-NN plugin keeps vectors in `knn_vector` fields and finds those nearest to a query's with the `knn` query.
It builds a graph (HNSW) over each segment with a native library, Faiss, or with Lucene. A graph finds a few near vectors
among millions fast, and costs in three ways that matter on a small device: writes and merges build it (most of the time of
indexing), it must be in memory to be fast (about 1.1 × (4 × dimensions + 8 × `m`) bytes for a vector), and what it finds
are most of the nearest, not all.

Edgewit runs on a Raspberry Pi next to other programs. The collections there are thousands to some hundred thousand
vectors, in indices that change all the time.

## Decision

- **No graph. A query compares every vector it may find**, and keeps the nearest in a heap of `k`. The answer is exact,
  there is nothing to build, and a write costs what its numbers do. A filter makes a search faster, where a graph has to
  search wider.
- **Vectors live in columns.** A vector is packed into whole numbers of 64 bits (two `float`s, four `half_float`s, eight
  bytes or 64 bits in each) that go, in order, into a column of the JSON field that also has the lengths of texts. Bits are
  kept as they are. So merges, replicas, snapshots, encryption and searchable snapshots work with no code of their own, and
  memory is the page cache's: the system gives it back when others need it.
- **`mode: on_disk` keeps a sketch of each vector too**, as do the compression levels `8x`, `16x` and `32x`: the sign of
  each number in one bit, and two numbers that turn a product with the signs into one with the vector. A query compares
  every sketch, then in full the vectors of the 10 × `k` nearest, 100 at least, or as many as `rescore.oversample_factor`
  says. So a query on 100,000 vectors of 384 dimensions reads 6 MB in place of 154 MB, which decides on an SD card and
  when the vectors do not fit in memory, and takes 9 ms in place of 39 ms. It costs 2 % more disk. The answer is then
  nearly exact: on 23,000 embeddings of English sentences (all-MiniLM-L6-v2) it had 99.6 % of the 10 nearest and 99.9 % of
  the 100 nearest. Limits (`max_distance`, `min_score`) still compare every vector. One kind of sketch serves all levels,
  as more bits change the answer little and cost as much more to read.
- **What tunes a graph is checked, kept and shown, and does nothing**: `method`, `engine`, the levels `1x` to `4x`,
  `method_parameters`, and the settings `index.knn.*`. Mappings and clients of OpenSearch work unchanged. The
  engine has one effect: a `max_distance` or `min_score` includes the limit itself with `lucene`, and not with `faiss`, as
  in OpenSearch.
- **The nearest are found while the query is compiled**, once for a shard, and then are a list of documents with scores
  (`search::gathered`). So `knn` works wherever a query does: in a `bool`, with aggregations, `sort` or `collapse`.
- **`filter` in `knn` comes first**, so `k` are found among what it lets through. Every other clause and the
  filter of an alias come after, so fewer than `k` may be left, as in OpenSearch.
- **The document-level security of a role comes first too.** Were hidden documents to take places among the nearest, a user
  would see fewer than `k` hits, and by moving the query's vector could find where a hidden one lies.
- **What a query finds counts towards the request circuit breaker** (ADR 0103): with a limit on the distance it can be every
  document of the shard, for each such clause.
- **A column has the vectors of a document's `nested` objects one after the other.** So the scan compares them all and finds
  the nearest documents at once; only the objects of those are then read from `_source` and compared again, for the
  scores and `inner_hits`. A `filter` on the objects themselves is not told by the columns: the objects of every document
  that has a value it asks for are read.
- **`script_score` runs one script, `knn_score`**, which scores the documents of any query by the same scan. It serves
  fields without `index.knn`, and measures in a space that the query names. There is no language of scripts to run.
- **Loops, not intrinsics.** Distances are summed in 16 lanes, which the compiler turns into the vector instructions of
  the processor it builds for. `unsafe` stays forbidden.

## Divergences

- `k` is for each shard. With the engine `faiss`, OpenSearch gives `k` for each *segment* of a shard, so its totals
  depend on how writes were merged.
- `_source` shows a vector as it was sent. OpenSearch rebuilds it from the index (`1` becomes `1.0`).
- A sort or an aggregation on a vector is a 400, where OpenSearch answers 500.
- `model_id` and the method `ivf`, which need training, are refused. The plugin's own endpoints (`_plugins/_knn/…`) are not
  there: there is nothing to warm up.
- The parameters of an `encoder` are not checked.

## Consequences

The time of a query grows with the number of vectors and their dimensions. For millions of vectors on one node, take more
shards or OpenSearch.

A node from before this version cannot open an index with a `knn_vector` field: upgrade every node before you create one.
