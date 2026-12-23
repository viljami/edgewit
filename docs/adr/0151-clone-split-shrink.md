# 0151. Clone, split and shrink copy the documents

Status: accepted. Spec §4 (index settings), §5 (endpoints). Builds on ADR 0150 (index blocks), ADR 0041 (tasks) and ADR
0098 (tasks in a cluster).

## Context

`POST /{index}/_clone/{target}`, `_split` and `_shrink` make a new index of one that takes no writes, with as many, more
or fewer shards. OpenSearch links the segment files of the source into the new index and deletes from each new shard the
documents that belong to another one. Edgewit was missing all three.

## Decision

- **The node asked runs it, as it runs a restore.** It refreshes the source, creates the new index through the cluster
  manager, copies the documents as `_reindex` does, each data node its own primaries, and answers once every document is
  in and searchable. `wait_for_completion=false` answers a task.
- **The new index is what the request says and nothing else.** It has the source's settings and mappings with the
  request's settings over them (`null` for the default). Aliases and `number_of_replicas` are not copied. No index
  template adds to it. It keeps the source's routing shards, so it can be split as far as its source.
- **Blocks and ingest pipelines come last.** A block would refuse the copy and a default pipeline would change it a second
  time. The new index gets both in one change of its settings after the documents.
- **Nobody reads a part.** Until that change the new index has a `read` block. A copy that fails deletes it. When the
  node stops halfway the block stays, and deleting the index and asking again is the way on.
- **The copy is counted.** In a cluster the documents read must be as many as a `_count` of the source finds with every
  shard answering. A primary that is away or moves meanwhile fails the request.
- **A restore and an import work the same way now:** their indices took part of a matching template, and in a cluster a
  default pipeline ran over the restored documents again.

## Consequences

- **Divergences:** the new index's documents start at `_version` 1, and it has no `index.resize.source.*` settings,
  because no file ties it to its source. A copy takes time and disk in proportion to the documents, where linked files
  take neither until segments merge. A source with a `read` block is refused with the block's 403. A missing source is a
  404, where OpenSearch 3.10.1 answers a 500 `null_pointer_exception`; so is an alias.
- Shards of the source may be anywhere: OpenSearch needs a copy of each on one node to shrink, Edgewit does not.
- A user needs `indices:admin/resize` on both indices. A role that restricts documents or fields of the source refuses
  the request, as in OpenSearch: the new index would show them.

## Alternatives

- Linking or copying segment files: a shard here is a tantivy index and a write-ahead log, whose sequence numbers and
  versions belong to it. A clone could copy both, but a split and a shrink would have to rewrite them, so all three would
  need the path chosen here as well.
