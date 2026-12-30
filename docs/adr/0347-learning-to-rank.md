# 0347. Learning to rank: OpenSearch's `_ltr` and `sltr`

Status: accepted. Spec §4.

## Context

The score of a search says how well the words fit. Which hit people want also depends on other things: whether the title has the word, how often a part is sold, how new a document is. [Learning to rank](https://docs.opensearch.org/3.10/search-plugins/ltr/index/) makes a list of such *features*, each a query, and a model trained elsewhere that turns their scores into one. The models are small: some hundred trees or a weight for each feature. They need no runtime and no memory to speak of, so they fit the edge better than any neural reranker.

The plugin (Apache 2.0) was read, and about 150 requests were compared with OpenSearch 3.10.1.

## Decision

- **Features, sets and models are a crate without IO,** `edgewit-ltr`: the documents of a feature store, their checks, the expressions of derived features, the normalizers and the rankers. It reads every format of the plugin: `model/linear`, `model/xgboost+json`, `model/xgboost+json+raw`, and of `model/ranklib` LambdaMART, MART and random forests, Coordinate Ascent, AdaRank, RankBoost, linear regression, RankNet and LambdaRank.
- **It calculates as Java does,** in `f32` and `f64` at the same places, so the scores are the same and not only the order.
- **A store is an ordinary index,** `.ltrstore` or `.ltrstore_<name>`, with the mapping and the documents of OpenSearch, so a store restored from a snapshot works.
- **`sltr` is looked up before the search,** as `indexed_shape` is (ADR 0199): the node that takes the request reads the element and puts it into the query, and shards see only the features. So nothing is cached, and a new version of a set counts at once.
- **The store is read as the system.** Whoever may search an index may rank with a model of any store, without a right to read the store.
- **`ltr`, `match_explorer` and `term_stat` are there too,** and `ltr_log` in `ext` shows the scores of the features, for training.

## Verification

- Rankings and scores of each kind of model, feature logs, `match_explorer` and `term_stat` are recorded from OpenSearch 3.10.1, as are the answers of the API.
- A model that XGBoost 3.5 trained on features logged by Edgewit gives the same scores in both.

## Documented divergences

- `template_language: script_feature` was refused until [ADR 0497](0497-scripts-as-features.md). Languages other than it, Mustache and derived expressions are refused when the element is stored.
- A RankLib model with more features than its set is refused when it is stored. OpenSearch fails when it ranks.
- `term_stat` counts the words of a shard. OpenSearch counts them for each segment, so its numbers change with a merge.
- `explain` works with parameters in derived expressions, where OpenSearch fails.
- Reading and deleting in a store needs a permission, `cluster:admin/ltr/featurestore/list` or `…/data`. OpenSearch asks for none there.
- `_cachestats` shows zeros, and `/_plugins/_ltr/stats` showed only the node that is asked until ADR 0372.
- The query `validating_ltr_query`, which the plugin uses inside, is not public.

## Consequences

- The image grows by about 0.3 MB, compressed.
- Training stays outside. The search quality tools (UBI and the Search Relevance Workbench) can give the judgments.
