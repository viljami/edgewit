# 0228. Search pipelines

Status: accepted. Spec §4 (search pipelines).

## Context

A search pipeline changes a search before it runs and its answer before it is sent: a filter that every search of an index gets,
fields under other names, more hits to choose from than are shown. Applications name one with `search_pipeline`, or an index has a
default. Edgewit accepted `_none` and called every other name "not defined".

## Decision

- **Seven of OpenSearch's processors, those that need no script and no model.** `filter_query` and `oversample` change the
  request; `rename_field`, `truncate_hits`, `collapse`, `sort` and `split` the answer. A pipeline with another one is refused when it
  is stored, with OpenSearch's `Invalid processor type`.
- **The node that a client asks runs the pipeline, on JSON.** `Pipeline::before` changes the body before it is parsed, checked for
  hidden and masked fields, or sent to other nodes; `Pipeline::after` changes the rendered answer. So a cluster, remote clusters,
  scrolls, points in time and the security filters need nothing new, and a search without a pipeline pays one look for the word
  `search_pipeline` in its body and one at the settings of the indices. A scroll's pipeline works on its first page, as in
  OpenSearch.
- **Which pipeline runs** is OpenSearch's rule: the URL's, else the body's name, else the object in the body, else
  `index.search.default_pipeline`. Indices that differ in it have none, and so does a request that names no index.
- **The setting is kept with those that Edgewit only shows,** as `index.hidden` is, so the format of the catalog stays.
- **Pipelines are metadata.** They live in `search_pipelines.json`, go to every node, and are part of `_cluster/state` and of a
  snapshot's global state.

## Checked

Eight compat tests recorded on OpenSearch 3.10.1: what is stored and refused, 38 searches through the processors, which pipeline runs
in 25 cases, and six searches in one `_msearch`. A cluster test stores on one node and searches on all.

## Consequences

- In a cluster, upgrade every node before storing a pipeline: an older manager does not know the file.
- **Documented divergences:**
  - No `script`, no processor that asks a model (`ml_inference`, `retrieval_augmented_generation` and their like; `rerank` came with ADR 0343), no
    `phase_results_processors`, no `verbose_pipeline`, and no counts of pipelines in `_nodes/stats`. (ADR 0504 adds the last two.)
  - 400 where OpenSearch answers 500: options of a processor that are no object.
  - A `separator` of `split` that is no regular expression is refused when the pipeline is stored; OpenSearch fails each search.
  - `sort` refuses a list with texts and numbers in it, with a reason of Edgewit's.
  - An error in the query of a search whose body has `search_pipeline` can name another column.
