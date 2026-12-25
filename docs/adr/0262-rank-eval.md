# 0262. How well searches rank

Status: accepted. Spec §4. Builds on ADR 0220.

## Context

`_rank_eval` runs searches whose results people have rated, and answers with one number for how well they rank. It is how a team tells whether a changed query is better or only different. Edgewit had no such endpoint.

## Decision

- **`GET|POST [/{index}]/_rank_eval`** takes OpenSearch's body: `requests` with `ratings`, `metric`, `templates` and `max_concurrent_searches`. The five metrics are `precision`, `recall`, `mean_reciprocal_rank`, `dcg` and `expected_reciprocal_rank`. As in OpenSearch, the metric's `k` replaces a search's `size`, and `summary_fields` its `_source`.
- **The searches run as a `_msearch` of the caller**, as those of templates do (ADR 0220): the endpoint reads the request, and a layer outside users and roles sends its searches and scores what comes back. So a cluster, document- and field-level security, aliases and index options need no code of their own. A caller needs `indices:data/read/rank_eval` on the indices, and what `_msearch` needs.
- **A search that fails** has its error in `failures`, by its id. The others count.
- **Errors** follow the parser of OpenSearch, which builds an object as soon as all its parts are there (`rank_eval/build.rs`). They are checked against 64 answers of OpenSearch 3.10.1.

## Where Edgewit differs

- A request that names a template which `templates` does not have is a 400 that names both. OpenSearch answers with a 500 (`NullPointerException`).
- A template that writes no JSON object is a 400 that names it, where OpenSearch says `Compressor detection can only be called on some xcontent bytes`.
- A template in Painless is refused as a language that is not supported.
- A template whose text breaks off is read whole before it is a search: OpenSearch may refuse an earlier mistake in it first.
