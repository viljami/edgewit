# 0161. Synonyms sets that change with a request

Status: accepted. Spec §4 (index settings) and §5 (endpoints). Builds on ADR 0147 (synonym filters) and ADR 0022 (cluster
metadata).

## Context

Synonyms change more often than an index. In OpenSearch 3.10 the rules are in the index settings, which change only while the
index is closed, or in a file that somebody copies to every node before calling a plugin's reload. Users have asked for an API
instead (opensearch-project/OpenSearch issue 13578). No OpenSearch release has one. Elasticsearch has `/_synonyms`, and the
issue proposes one like it.

## Decision

- **A set has a name and up to 10,000 rules,** each with an id: `PUT|GET|DELETE /_synonyms/{set}`, `GET /_synonyms` and
  `PUT|GET|DELETE /_synonyms/{set}/{rule}`. The paths and the bodies are those clients know from Elasticsearch. The code is
  written from scratch.
- **A filter names its set:** `{"type": "synonym_graph", "synonyms_set": "shop"}`, for `synonym` too.
- **Only searches use a set.** Documents already indexed would not follow a change. OpenSearch has a rule for this:
  `updateable: true` makes a filter search-only, and a field with it as `analyzer` is a `mapper_exception`. Edgewit now takes
  `updateable: true` with the same errors, and a filter with a set always has it.
- **A change is all or nothing.** The rules are checked, the analyzers of every index with the set are built, and only then is the
  file written. Rules that one index cannot use are a 400 that names it. Elasticsearch stores them and leaves the synonyms out.
- **The rules of a filter let words stand for each other at most 1,000,000 times,** also without a set. A rule of `n` equal
  words does so `n * (n - 1)` times: one of 4,000 words took minutes to read, while writes waited. Ten thousand rules of ten
  words fit, and so does one of 1,000. An index that has more in its settings already keeps them.
- **A set stays while an index uses it,** and an index gets only a set that exists.
- **The sets are in `synonyms.json`,** one more metadata file: the cluster manager publishes it, and a snapshot's global state
  holds it. The next search on every node reads the change.
- **`catalog::synonyms` ties the sets to the indices** under the catalog's lock. Indices with the same definitions share their
  analyzers, so a data stream of 100 backing indices holds the rules once.

## Consequences

- The files of indices do not change. Upgrade every node of a cluster before creating a set.
- Restoring an index needs its set: create it first, or restore the global state too. The same goes for an index followed from
  another cluster.
- A restored global state may lack a set that an index uses, or have rules that do not fit it. That index searches without
  synonyms, and the log names the set.
- An index with a set cannot be restored to OpenSearch as it is.
- `synonyms_path` stays refused: a set does what a file would.
- If OpenSearch ships an API of its own, Edgewit follows it.
