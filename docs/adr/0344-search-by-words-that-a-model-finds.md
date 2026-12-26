# 0344. Search by words that a model finds

Status: accepted. Spec §4 (`neural_sparse`, ingest and search pipelines, `_plugins/_ml`). Uses ADR 0233 (`rank_features`), ADR 0341 (how processors and queries ask a model), ADR 0342 (models inside Edgewit) and ADR 0228 (search pipelines).

## Context

A search by vectors finds what means the same, and cannot say why; it also needs an index of vectors. A sparse encoder stands between that and a search by words: it gives a text the words that stand for it, those in it and others, each with a weight. The question gets words too, and a document scores the sum of the products. OpenSearch has the query `neural_sparse`, the processor `sparse_encoding`, a processor that searches in two phases, and the models `SPARSE_ENCODING` and `SPARSE_TOKENIZE`.

## Decision

- **Words live in a `rank_features` field**, as in OpenSearch, so the index needs nothing new: one column of numbers for each word.
- **Our own scorer sums them up**, 4096 documents at a time and word by word, as Lucene's `BooleanScorer` does. A union of one scorer for each word would compare all of them at each document, and an expanded question can have a hundred words. Sums are `f64` and rounded once, as Lucene's are, so that scores are the same to the last digit.
- **The words of a question come from four places:** the query (`query_tokens`), a model, an analyzer that is named, or without any of these the analyzer `bert-uncased`.
- **The analyzer `bert-uncased` is part of Edgewit:** the vocabulary of BERT with the weights that OpenSearch ships, packed into 176 KB. The larger `mbert-uncased`, with 100,000 pieces of many languages, is left out: 2.1 MB in every image for few users.
- **A crate for the words of BERT, `edgewit-wordpiece`**, cuts words for the analyzer and for the tokenizers of `edgewit-encoder`, so that there is one implementation and the core does not depend on networks.
- **A name with a dot is a word like others.** Pieces such as `.` and `...` are common. The core's columns split names at dots, so `features::path` writes another character in place of a dot, for `rank_feature`, `neural_sparse` and the index alike.
- **A model is asked for words as for vectors** (ADR 0341): `ingest::models::Wish` says for what, and `neural_queries` puts the words into the query. `text_embedding` and `sparse_encoding` are one implementation with two kinds of answers.
- **Two phases without knowing the words:** `neural_sparse_two_phase_processor` runs before a model is asked. It leaves the query a note that only its strongest words count, and adds a `rescore` with the same query for the others. The words are cut where they are known. The note is a parameter with a name that OpenSearch does not have.
- **Sparse models inside Edgewit** are the networks of ADR 0342 with the head that guesses masked words. Of each piece of the vocabulary the best guess in the text counts. How often the logarithm is taken, and which share of the largest weight is dropped, is read from the script or the graph, as OpenSearch's tool writes it; we run no code. The head's matrix is the vocabulary once more in most models, and is kept once.
- **`SPARSE_TOKENIZE` has no network:** it cuts a question and looks up weights in `idf.json`.

## Verification

- For BERT, DistilBERT and RoBERTa as ONNX and TorchScript, with one and two logarithms and with and without dropped words, the same words are found as by PyTorch, with weights within 0.00001.
- The query was compared with OpenSearch 3.10.1: scores, order, explanations, errors, `nested`, `bool`, `rescore`, highlighting and `_analyze`. The differences are those below.

## Consequences

- An index that was written before this version does not find names with a dot until it is reindexed. Before, they were not found at all, as documented.
- The image grows by about 0.2 MB.
- **Documented divergences.** `sparse_vector` fields, with their approximate search, are not there; `method_parameters` is checked and does nothing. `mbert-uncased` is not there. `_analyze` counts places by characters as in every other analyzer, where OpenSearch's counts those beyond the basic plane twice. Models built like GTE (`…-doc-v3-gte`) do not run inside Edgewit; a model server can run them.
