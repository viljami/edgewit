# 0153. The `user_agent` ingest processor

Status: accepted. Spec §5 (Ingest pipelines). Builds on ADR 0043 (parsing processors).

## Context

Access logs carry a user agent string, and dashboards split them by browser, system and device. OpenSearch's
`user_agent` processor derives those from `uap-core`, a list of 1,103 regular expressions (323 for browsers, 164 for
systems, 616 for devices) in which the first that matches decides. Edgewit refused the processor.
<https://docs.opensearch.org/3.10/ingest-pipelines/processors/user-agent/>

## Decision

- **The list of OpenSearch 3.10.1 is built in**, unchanged, under the Apache licence 2.0 named in the file
  (`crates/edgewit-core/src/ingest/processor/user_agent/regexes.yml`). A newer one comes with a newer OpenSearch.
- **One automaton per list says which expressions match**; the first of them then runs on its own for its groups.
  Java tries the expressions one after the other, up to 1,103 for a string nobody knows.
- **Memory:** the automatons are built when the first document needs them, and take 22 MB. The one for a list keeps no
  groups: with them, one search of the browsers needed 750 MB. A single expression is compiled when it first matches,
  and the space of its search is given back afterwards. With all 1,103 compiled it is 42 MB.
- **`regex_file` takes `_default_` only.** OpenSearch reads other files from its configuration directory; Edgewit answers
  that the file doesn't exist, as OpenSearch does for a missing one.

## Consequences

- 6,618 strings made from the expressions give the fields OpenSearch 3.10.1 gives, with `ecs` and without. One string
  per expression is kept in the tests.
- What OpenSearch does is kept where it surprises: a name replaces only its first `$1`, and Firefox 121 has the version
  `121.0.`.
- The binary grows by the list's 200 kB.
