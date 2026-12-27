# 0348. Measuring search quality: User Behavior Insights and the Search Relevance Workbench

Status: accepted. Spec §4.

## Context

A shop changes a boost and wants to know whether searches got better. `_rank_eval` (19.3.0) answers that for one request with ratings in it. OpenSearch has two plugins around it. [User Behavior Insights](https://docs.opensearch.org/3.10/search-plugins/ubi/index/) (UBI) keeps what people searched and what they clicked. The [Search Relevance Workbench](https://docs.opensearch.org/3.10/search-plugins/search-relevance/using-search-relevance-workbench/) keeps query sets, search configurations and judgments, and runs experiments with them: it compares two searches, measures one by judgments, or tries 82 ways to combine the two queries of a hybrid search.

All of it is counting, so it costs little and fits the edge. Judgments by a language model, schedules and `stats` are in ADR 0349. Both plugins (Apache 2.0) were read, and about 80 requests were compared with OpenSearch 3.10.1.

## Decision

- **The counting is a crate without IO,** `edgewit-relevance`: samples of queries, judgments from clicks (COEC), the metrics, the likeness of two lists, the variants of a hybrid search and the signature of an experiment.
- **The indices are OpenSearch's,** by name, mapping and documents: `search-relevance-queryset`, `search-relevance-search-config`, `search-relevance-judgment`, `.plugins-search-relevance-experiment`, `search-relevance-evaluation-result`, `search-relevance-experiment-variant`, `ubi_queries` and `ubi_events`. Dashboards read them on their own.
- **A search with `ext.ubi` is kept in the background.** The node that takes the search writes the document after it has the answer. A write that fails is logged and does not hurt the search.
- **An experiment runs on the node that takes the request,** four searches at a time, so that it does not push other searches out.
- **It searches as the user who wrote it.** So do samples of `ubi_queries` and judgments from `ubi_events`. The plugin's own indices are read and written as the system, and the permissions for that are those of the plugin.
- **The text of a query is escaped** when it takes the place of `%queryText%`, so a query with a quote in it searches for the quote. OpenSearch puts it in as it is.

## Verification

- What experiments of each type write, judgments from clicks, kept searches and refusals are recorded from OpenSearch 3.10.1.

## Documented divergences

- A request with a value of a wrong type, or without a value that is needed, is a 400 with a reason. OpenSearch answers most of them with a 500 (`class_cast_exception`, `null_pointer_exception`).
- `PATCH` of an experiment that is not there is a 404, not a 500.
- A judgment without `judgmentRatings`, or with a query without text, gets the status `ERROR`, and so does an experiment that compares with a search that cannot be read. In OpenSearch they stay `PROCESSING`.
- A kept search without an `object_id_field` has the `_id`s of its hits. OpenSearch writes the numbers that Lucene gives documents, which change with a merge.
- A sample of searches never has the search without words.
- The hash of search configurations in `inputSignature` is OpenSearch's as long as the fields of the query are in the order of the alphabet. Another order of the same fields is no change for Edgewit.
- With security on, a `_search` of these things cannot look up documents of other indices or have a search pipeline of its own.
- An experiment that runs when its node stops stays `PROCESSING`, as in OpenSearch. Delete it and start it again.

## Consequences

- Clicks can become the labels that learning to rank (ADR 0347) trains on.
- The image grows by about 0.2 MB, compressed.
