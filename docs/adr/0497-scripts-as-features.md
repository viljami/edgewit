# 0497: Scripts as features of learning to rank

- Date: 2026-12-30
- Changes: [ADR 0347](0347-learning-to-rank.md), which refused `template_language: script_feature`

## Context

A feature of learning to rank is a query, an expression over other features, or in OpenSearch a script. The third kind was refused, since Edgewit ran no Painless. Now it does
(ADR 0486 to 0496).

The plugin of OpenSearch 3.10.1 was read, and about 110 scripts and stored elements were compared with it.

## Decision

- **A feature runs in the context `score`**, as the script of `script_score` does, with its limits: 10 seconds and 64 MB for a run, and `timeout` and cancelling after each. It scores every
  document. A score below 0 fails the search.
- **`params` has what OpenSearch gives:** the params of the script, those that the feature takes from the search, with the names of `extra_script_params`, and `feature_vector`, the scores of the
  features before it. With `term_stat` in the params, `termStats`, `matchCount` and `uniqueTerms` have the numbers of words. `extra_logging.get()` gives a map that `ltr_log` shows.
- **A template is checked when it is stored**, but its script is compiled when it runs, as in OpenSearch. So a set may be written before the script that it names by `id`.
- **The numbers of words are those of `term_stat`** (ADR 0347), so both kinds of feature see the same.
- **A script is not asked about documents that a role hides**, and a user with masked fields gets a 403, as in ADR 0488.

## Differences that stay

- `feature_vector` and `termStats.get()` are ordinary maps that cannot be changed. OpenSearch's fail for a key that is no text, `termStats` for an unknown one, and the entries of
  `termStats` all have the numbers of `df` there.
- The lists of `termStats` are in the order of the words. In OpenSearch the order is that of a hash.
- With `named_query` in `ltr_log`, OpenSearch fails when a script asks for `extra_logging` in a query that also gives the hits their scores. Edgewit logs.
- A score that is no number makes a document no hit where hits come by their scores, and it counts in the total, as in OpenSearch (ADR 0494).
