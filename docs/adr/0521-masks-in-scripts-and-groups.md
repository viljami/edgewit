# 0521: Masks in scripts, groups and suggestions

- Date: 2027-01-02
- Changes: [ADR 0247](0247-masked-values-in-searches.md) and [ADR 0488](0488-scripts-in-searches.md), which refused these requests; [ADR 0227](0227-term-vectors.md) and [ADR 0045](0045-validate-and-explain.md), which refused restricted users

## Context

A user whose roles have `masked_fields` got a 403 for every script in a search, for `collapse`, suggesters, significance aggregations and `top_hits` by a masked field, and for `explain`. A user with any restriction got one for `_explain` and `_termvectors`.
OpenSearch 3.10.1 answers all of them. 64 requests were sent to both.

## Decision

- **A script reads masks.** `doc['card'].value` of a masked `keyword` is the mask. `termFreq`, `totalTermFreq` and `sumTotalTermFreq` look words up, so they count none in a masked field: a count of 1 would confirm a guess.
- **A group is found again by its mask.** The hits of a `collapse` group, and of a bucket with `top_hits`, come from a second search. That search cannot ask for the real value, which the node that was asked does not know. An internal query, `_showing`,
  finds the documents whose field shows a given mask. It finds nothing that the user is not shown.
- **Suggesters have no words of a masked field**, and a masked `completion` field has no entries.
- **Significance aggregations** compare masks. What they compare with is a count by query, which finds no masks, so `bg_count` is 0, as in OpenSearch.
- **`_explain` and `_termvectors` apply the roles.** A document that a `dls` hides is not there. The words are those of the document as the user sees it. The explanation does not show the query of the role.
- **Real values stay refused.** A masked number, date, address or `text` with `fielddata` in a script, sort or aggregation is a 403, because Edgewit masks whole strings only. The mask of a single word can show what the mask of the whole text hides.
- **While a cluster is being upgraded**, whatever reads the values of a masked field is refused until every node runs this version. An older node would answer with real values.

## Differences that stay

- `inner_hits` of a `collapse` by a masked field show the hits of the group. OpenSearch shows none.
- A masked field that is no `keyword` is a 403 in aggregations, sorts and scripts. OpenSearch answers with a 400, a 500 or no buckets, depending on the type.
- An `alias` field that points to a masked field has no values in an aggregation. OpenSearch counts its masks.
- `term_statistics` is a 403 for a role with `dls`. OpenSearch counts the words of hidden documents.
- A text sent to `_termvectors` in the request has no words in a field that the roles hide. OpenSearch shows them, with counts of 0.

## Consequences

- `restrict::mask::in_use` lists only what stays refused; a script is refused when it opens the field.
- A search with masks that groups by a `keyword` masks each value of the field, for each group.
