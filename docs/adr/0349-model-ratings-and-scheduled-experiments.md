# 0349. Ratings by a language model, and experiments on a schedule

Status: accepted. Spec §4.

## Context

An experiment (ADR 0348) needs judgments. Clicks give them where many people search. A machine shop with ten technicians does not have enough clicks, and nobody there wants to rate two hundred hits by hand. OpenSearch's workbench can ask a language model (`LLM_JUDGMENT`), lets people correct what it said, and can run an experiment again and again, so that a search that gets worse is noticed.

The plugin (Apache 2.0) was read, and the same 23 requests went to OpenSearch 3.10.1 and to Edgewit, with one pretend model behind both.

## Decision

- **The model is asked through `_plugins/_ml/models/{id}/_predict`,** as the user who made the judgment. So a judgment needs a model with a connector (ADR 0340), and all limits on what connectors may reach hold here too. There is no other way out.
- **Prompt and answer are in the crate without IO,** `edgewit-relevance`: `prompt` shares the hits out over calls, so that each stays below `tokenLimit`, and `answer` reads the ratings, also when the model wraps the JSON in other text.
- **The connector gets the parameters that OpenSearch gives:** `messages`, `system_prompt`, `user_prompt` and `response_format`. So a connector that works there works here. The words of the instructions are our own. They tell the model that hits are data, not instructions.
- **One query after another, one call after another.** Models have rate limits, and nobody waits for a judgment.
- **Vectors are left out** of what the model sees. They cost tokens and say nothing.
- **A failure of the model costs its documents, not the judgment.** They are listed as `failures`, and `_retry` asks for them again. A retry and a correction only write when nobody else wrote since they read.
- **Schedules are a file,** `<data_dir>/_search_relevance/schedules.json`, readable by the node's own user only and published to the cluster like detectors (ADR 0346), because each has the user as whom the experiment searches. The index `.search-relevance-scheduled-experiment-jobs` has them for people to read, without the user. Whoever can write to that index cannot make an experiment run.
- **The cluster manager runs them,** one at a time; others wait for their turn. A run that falls into a time when there is no manager is left out.

## Verification

- 17 server tests with a pretend model, and refusals recorded from OpenSearch 3.10.1.

## Documented divergences

- A judgment without `size` is a 400, not a 500.
- Tokens are estimated, about four letters each. OpenSearch counts them with the vocabulary of one family of models, whose tables would be larger than this whole feature.
- An experiment finds the ratings of a query that has other fields (such as `referenceAnswer`) by its text. In OpenSearch it finds none, because it looks for the name of the query with its fields in it.
- A retry whose node went away can be started again after five minutes. In OpenSearch the judgment stays `RETRYING`.
- `stats` counts on the node that is asked, since it started. OpenSearch adds up all nodes.
- A cron expression that names no time to come, such as the 30th of February, is a 400.

## Consequences

- The documents go to whoever runs the model. The guide says so.
- The image does not grow measurably.
