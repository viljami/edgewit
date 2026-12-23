# 0184. A pipeline may split a document into many

Status: accepted. Spec §4 (ingest pipelines). Builds on ADR 0042 (pipelines) and ADR 0157 (pipelines in a cluster).

## Context

Gateways, cloud logs and batch exports send one message with a list of events. A search needs a document for each event.
In OpenSearch and Elasticsearch a pipeline gives one document for each it gets, so something in front, such as Logstash
or Data Prepper, has to split the list. Elasticsearch issue 56769 asks for it, with 93 votes and no plan to do it.

## Decision

- **A processor, `split_document`,** not an option of the write: the pipeline knows the shape of the message, and what comes
  before and after the split belongs there too. `field` names the list. Each element becomes a document with the
  other fields, under `target_field` or, with `add_to_root`, among them. The name says what is split; `split` already
  splits a string.
- **Ids come from the document's id.** `m1` becomes `m1-0`, `m1-1` and so on, so a retry overwrites the same documents instead
  of adding more. Without an id each part gets a generated one. Later processors may set another.
- **The rest of the pipeline runs on each part,** the final pipeline included. `_ingest._split` says which element it has. The
  handlers of a processor, or of the pipeline, handle the part that failed.
- **Pipelines run before anything is written, so a part that fails in one keeps the whole document out.** Half a message is worse
  than an error that can be sent again. Once writing starts, each part is a write of its own, on its own shard, and may fail alone.
- **One item in the answer for each action of the request.** Clients match items with actions by position. The item is that of
  the first part that failed, else of the first part, so a client that knows nothing of a split still sees each failure.
  `split_into` holds what became of every part. `PUT /{index}/_doc/{id}` answers the same way.
- **No conditional writes.** `if_seq_no` names a version of a document that is not written. Such a write is a 400.
- **Limits:** a document becomes at most 10,000 documents and 64 MiB of repeated fields (400), those of a request at most
  256 MiB (429). Without them, a message of 1 MB could ask for gigabytes.
- **What a request is split into counts in the memory of writes** (ADR 0120), beside its body, until it is answered. A node with
  1 GB has room for 100 MB of split fields for all its writes together, not 256 MiB for each: ten documents of 6 KB with 4,000
  elements each took 1.4 GB, which stopped such a node.
- **In a cluster the node the client asks splits,** and sends each part to its shard as a `_bulk` (ADR 0157).

## Consequences

- A document sent again with a shorter list leaves the last parts of the longer one behind.
- An element may set `_index` or `_id` with `add_to_root`, as with OpenSearch's `json` processor. With security on, the user needs
  the right to write there.
- `_reindex` counts a split document as one, as `_bulk` does.
- Every node must know the processor before a pipeline uses it: an older one refuses the documents of that pipeline.
- **Divergence:** OpenSearch refuses the processor with a 400, so such a pipeline does not move there unchanged.
