# 0220. Search templates and stored scripts

Status: accepted. Spec §4 (search templates, stored scripts).

## Context

A search template keeps the query on the server and leaves the values to the application: `_search/template`,
`_msearch/template`, `_render/template`, and the templates stored at `_scripts/{id}`. Edgewit answered all four with a 404. The
alerting plugin had a small mustache engine of its own (ADR 0195), without `url`, and wrong in what `join` and comments write.

## Decision

- **One mustache engine, `edgewit_core::mustache`,** a port of what OpenSearch runs: mustache.java 0.9.14 with OpenSearch's
  `toJson`, `join` and `url`. Which line ends go, what a list or an object prints as, and which mistakes pass are that
  library's, so they are ported and not derived from the mustache specification. Alerting uses it too. Its expected outputs, 184
  templates that render and 26 that do not, are OpenSearch's answers.
- **A template becomes the search a client would have sent.** The endpoint reads the request and renders it. A layer outside
  users and roles then sends the result on as `_search` or `_msearch`, and adds `status` to the answer. So routing in a cluster,
  permissions, documents and fields a role hides, remote clusters and the slow log need no second implementation. OpenSearch
  checks both actions as well.
- **The template decides what to search, the request how.** Of the URL, `routing`, `preference`, `scroll`, `search_type`,
  `ignore_unavailable` and their like go on. `size`, `from`, `q` or `sort` in the URL are accepted and have no effect, and
  `explain` and `profile` count in the request only, as in OpenSearch.
- **Only what runs can be stored.** `mustache` is the one language of `_scripts`. A painless script is refused with the error
  OpenSearch has for a language that is not installed; stored silently, it would fail later, in the search that names it.
- **Stored scripts are metadata.** They live in `scripts.json` next to the templates of indices, go to every node, and are part of
  `_cluster/state` and of a snapshot's global state.
- **A template writes at most 10 million parts or 64 MiB,** and 100 sections can be open. A template of 200 bytes with nine loops
  over one list of a hundred would otherwise run for days. A message of an alert has 1 million parts and 1 MiB.

## Checked

Ten compat tests recorded on OpenSearch 3.10.1: 66 requests to the endpoints with their whole answers or errors, 15 kinds of
values in one template, several searches in one request. 168 more requests compared by hand.

## Consequences

- In a cluster, upgrade every node before storing a script: an older manager does not know the file.
- Messages of alerts change in four places, to what OpenSearch writes: `{{#join}}` around the name of a value that is no list
  writes the name, a comment alone on its line keeps the end of the line, `{{#url}}` works, and
  a message that reads `ctx.results.0` after a search that failed is refused, not sent with a gap.
- **Documented divergences:**
  - `painless` and `expression` scripts cannot be stored, and `/_script_language` and `/_script_context` are not there.
  - 400 where OpenSearch answers 500: a missing `source`. Malformed JSON is described in Edgewit's words.
  - The `source` parameter in the URL is not read, and `format=yaml` is refused.
  - `HEAD /_scripts/{id}` answers 200 or 404, where OpenSearch has a 405.
  - There is no limit on how many templates are compiled in five minutes (75 in OpenSearch).
  - Keys of an object come in the order of Java's `HashMap`; those that share a bucket come by name.
  - Integers over 64 bits print as doubles.
  - Of Java's methods, a template can call `length`, `empty`, `blank`, `trim`, `strip`, `toLowerCase` and `toUpperCase` of a
    string, and `size` of a list. `{{*name}}` writes nothing.
