# 0504: Pipelines that say what they did

- Date: 2026-12-30
- Extends: [ADR 0228](0228-search-pipelines.md) and [ADR 0296](0296-hybrid-search.md)

## Context

A search pipeline changed a search without a trace. OpenSearch has three ways to look into one: `verbose_pipeline` shows each step of a search, `_nodes/stats/search_pipeline` counts the steps of all searches, and
`hybrid_score_explanation` shows how the scores of a `hybrid` were joined.

## Decision

- **One `Watch` goes with a search** through its processors. It adds to the counts of a stored pipeline, and with `verbose_pipeline` it also keeps the data before and after each processor. Without the option nothing
  is copied.
- **The counts live beside the stored pipelines, in memory.** A pipeline that is stored again keeps the counts of the processors that it still has.
- **`verbose_pipeline` stays on the node that was asked.** Other nodes may be older and would refuse the key.
- **The search explains the scores of a `hybrid` while it joins them,** as only then every query's comparable score is known. The processor in the pipeline is a flag for that, and does nothing on its own.
- **A `hybrid` has an explanation of its own,** `combined score of:`, in searches and in `_explain`. Until now it was that of the `dis_max` inside.

## Differences that stay

- `input_data` and `output_data` show a query as it was sent. OpenSearch shows it with every option it could have.
- With `verbose_pipeline`, the processor `hybrid_score_explanation` shows the same hits before and after itself: they were explained already.
- `explain` does not change the score of a hit. OpenSearch makes the scores of a `hybrid` comparable twice when it explains them, so a hit with a score of 0.1771 gets 0.1769, and what the explanation adds up to is not
  the score it shows.
- With `collapse`, each hit is explained by its own scores. OpenSearch shows some hits those of others.
- Two `hybrid_score_explanation` in one pipeline work as one, and a processor before it may change the order of the hits. OpenSearch answers the first with a 500, and goes by the order in the second.
- With the filter of an alias or a role, `_explain` shows a `hybrid` as a `dis_max`.

## Consequences

- Of the search pipelines, only the two processors for agents are missing.
