# 0343. Hits ranked by a model

Status: accepted. Spec §4 (`_search/pipeline`, `ext`, `_plugins/_ml`). Uses ADR 0228 (search pipelines), ADR 0341 (how a processor asks a model) and ADR 0342 (models inside Edgewit).

## Context

A search finds good candidates and often puts the best one third. A cross-encoder reads the question and one text together and says how well the text answers it. That is far more exact than comparing two vectors, and far slower: one run of the model for each pair, so it is for the first ten to fifty hits and not for an index. OpenSearch does it with the `rerank` processor of its neural search plugin, and ML Commons' `TEXT_SIMILARITY` models.

## Decision

- **`rerank` is a response processor** of a search pipeline, with OpenSearch's two kinds. `ml_opensearch` asks a model for the score of each hit. `by_field` takes a number that the hits have, for example one that another processor wrote.
- **The text of the search comes from `ext.rerank.query_context`:** `query_text`, or `query_text_path`, a path in the search. The path is one in the search as OpenSearch writes it out, where `{"match": {"title": "text"}}` is `{"match": {"title": {"query": "text"}}}`. We write out those queries that have a text and leave the others as they were sent.
- **A processor that asks waits, as in an ingest pipeline (ADR 0341).** It leaves the answer alone and writes down its question; the node asks the model, and the pipeline goes on at that processor. Processors stay free of waiting and of the network, and one mechanism serves both kinds of pipelines.
- **The caller asks the model.** `cluster:admin/opensearch/ml/predict` is checked for who searches, and the answer that the model sees has already lost what a role hides.
- **`edgewit-encoder` runs the rankers:** the same networks as for vectors, read with the pair of texts, and then the head that makes a score of the first piece. BERT, RoBERTa, DistilBERT, MPNet, ALBERT and ELECTRA have different heads, which a table of names tells apart. When a pair is too long, the longer text is cut first, as the original tokenizer does it.
- **Nothing in the body reaches other nodes.** The node that was asked keeps `ext` for its pipeline and leaves it out of what it sends on.

## Verification

- For six kinds of models as ONNX and as TorchScript, all scores are within 0.00001 of those of PyTorch, long pairs included.
- 133 requests with what is stored, refused and answered were compared with OpenSearch 3.10.1. The differences are those below.

## Consequences

- One request more to a model for each search, or one computation for each hit. With the smallest of OpenSearch's rankers (`ms-marco-TinyBERT-L-2-v2`, 18 MB), 20 short hits took 6 ms on four cores.
- `ext` with a part of a plugin that Edgewit does not have is refused as in OpenSearch, with a 400.
- **Documented divergences.** Where OpenSearch 3.10.1 fails with a 500, Edgewit says what is wrong with a 400 (no `ext.rerank`, a `query_text` or a field that is no text) or goes on (`size: 0`, `track_total_hits: false`). A pipeline can ask two models; OpenSearch forgets the question after the first. Equal texts are sent to a model once.
- As in OpenSearch, `query_text_path` cannot reach into a `neural` query, which is a vector by then. Give `query_text` instead.
- A scroll ranks its first page only, as all response processors do (ADR 0228).
