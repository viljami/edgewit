# 0345. Ask a model anything from a pipeline

Status: accepted. Spec §4 (ingest and search pipelines). Uses ADR 0340 (models behind a connector), ADR 0341 (how processors ask a model) and ADR 0228 (search pipelines).

## Context

`text_embedding`, `sparse_encoding` and `rerank` each know one kind of model. Models also translate, sort into classes, pick out names, rewrite questions and sum up. OpenSearch has one processor for all of these, `ml_inference`, in three places: when a document is written, before a search and after it. Its options say which values go to the model under which names, and where parts of the answer go.

## Decision

- **One description of a question for all three processors,** `inference::Inference`: the maps, the template of the request, and how a part of the answer is found. Each processor adds where its values come from and go to.
- **They wait like the others** (ADR 0341). `ingest::models::Wish::Answer` has the body of a `_predict` as its text, and the whole answer of `_predict` as its answer. So equal questions are asked once, and what a caller may do is checked in one place.
- **Request processors can wait now too.** `Pipeline::before` stops at a processor that waits and says where, as `after` does since ADR 0343.
- **`neural` and `neural_sparse` queries of such a search are resolved after its request processors,** since a model may write or change them. For all other searches this stays in front of the node (`neural_queries::layer`).
- **Paths and templates come from `edgewit-ml`,** which already read connectors with them. The core now depends on that crate, which has no network and no dependencies of its own.
- **A model's answer goes into a `query_template` as it is,** so a model can write a whole query, as in OpenSearch. The search then runs with the rights of its caller like any other.

## Verification

- 145 requests were compared with OpenSearch 3.10.1. The differences are those below, and how some errors are worded.

## Consequences

- **Documented divergences, where OpenSearch 3.10.1 fails or keeps only a part:** several questions before a search all change it (only one counts in OpenSearch); two outputs with the same part of an answer each get it (500); a hit field and `ext` in one map work (the answer is no JSON); an input with the name of a `model_config` takes its place when documents are written, as it does in searches (`class_cast_exception`); with `one_to_one` the hits keep their order.
- Maps with anything but text in them, and JSON paths with filters or slices, are refused when the pipeline is stored.
- A Mustache template in a model's answer stays as it is.
