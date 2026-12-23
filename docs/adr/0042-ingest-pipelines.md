# 0042. Ingest pipelines without scripts

Status: accepted. Spec §5.

## Context

OpenSearch can change each document on its way in: an ingest pipeline is a list of processors (`set`, `rename`,
`convert`, `date`, ...) stored with `PUT /_ingest/pipeline/{id}`, chosen by `?pipeline=` on a write or a `_bulk`
action, or by the index settings `index.default_pipeline` and `index.final_pipeline`. `_simulate` runs one over sample
documents. Clients and shippers that were set up for OpenSearch name pipelines, and until 3.3 Edgewit refused them.
<https://docs.opensearch.org/3.10/ingest-pipelines/>

Edgewit has no Painless, so `script` processors and `if` conditions cannot run. Most pipelines in the field use only
the plain field processors.

## Decision

Milestone 1 (3.3.0) delivers a usable subset; milestone 2 adds the parsing processors.

- **The pipeline API:** `PUT`, `GET`, `DELETE /_ingest/pipeline/{id}` and `GET /_ingest/pipeline`, with OpenSearch's
  answers and errors. Pipelines are parsed when stored, so a bad one is refused at once with OpenSearch's
  `parse_exception` and its `processor_type`, `processor_tag` and `property_name`. They are kept in
  `<data_dir>/ingest_pipelines.json`, which a cluster syncs like the other metadata files.
- **`_simulate`**, stored (`/_ingest/pipeline/{id}/_simulate`) or inline (`/_ingest/pipeline/_simulate`), with
  `verbose` and its `processor_results`.
- **Pipelines on writes:** `?pipeline=` on index, create and `_bulk`, a `pipeline` key in a `_bulk` action line,
  `index.default_pipeline` (`_none` turns it off) and `index.final_pipeline`, in OpenSearch's order. A pipeline may
  move a document to another index, whose own final pipeline then runs; a final pipeline that moves one fails with
  OpenSearch's error. `drop` answers OpenSearch's `noop` item, and `_bulk` reports `ingest_took`.
- **Processors in milestone 1:** `set`, `append`, `remove`, `remove_by_pattern`, `rename`, `copy`, `dot_expander`,
  `lowercase`, `uppercase`, `trim`, `urldecode`, `convert`, `bytes`, `split`, `join`, `sort`, `gsub`, `json`, `date`,
  `drop`, `fail`, `pipeline` and `foreach`, with `ignore_missing`, `ignore_failure`, `on_failure`, `tag`,
  `description`, Mustache templates (`{{field}}`, `{{{field}}}`) and the `_ingest` metadata. Java's regular
  expressions, `split` and `toString` rules and date patterns are followed so the output matches OpenSearch's.
- **Refused with a 400:** `script`, `if` and any processor not listed, each by name, so a pipeline never runs half of
  what was asked.
- **Permissions:** `cluster:admin/ingest/pipeline/get`, `put`, `delete` and `simulate`, as in OpenSearch. A document that a
  pipeline moves needs `indices:data/write/bulk[s]` on its new index, and `indices:admin/create` when that is missing, as
  OpenSearch checks each write again after its pipelines. Until vNEXT only the index of the request was checked.

## Consequences

- **Documented divergences.** No scripts and no `if`. In a cluster a pipeline may not change `_index` or `_id`,
  because the document was routed before the pipeline ran; it is refused with a 400. `_routing` set by a pipeline is
  ignored. `dest.pipeline` in `_reindex` is not supported yet. Mustache sections are refused.
- **Milestone 2:** `grok` (with `_ingest/processor/grok`), `dissect`, `kv`, `csv`, `html_strip`, `date_index_name`,
  `fingerprint`, `community_id`, `dest.pipeline` in `_reindex`, and a cluster pipeline that moves a document.
- Shippers such as Fluent Bit and Vector can still transform before sending; pipelines let clients that expect
  OpenSearch's run unchanged.
