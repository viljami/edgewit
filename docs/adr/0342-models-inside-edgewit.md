# 0342. Models inside Edgewit

Status: accepted. Spec §4 and §6 (`_plugins/_ml`, `ml.*`). Uses ADR 0340 (models over the network) and ADR 0341 (vectors from models).

## Context

Search by meaning needed a model server, or a service on the internet. Edge machines often have neither. OpenSearch runs models on its own nodes, with PyTorch or ONNX Runtime through DJL: native libraries of several hundred MB. Small embedding models, such as MiniLM with 90 MB of weights, answer in tens of milliseconds on one core, so the model is not the problem, but the runtime is.

## Decision

- **`edgewit-encoder` computes BERT and its relatives itself:** BERT, RoBERTa (with XLM-R), DistilBERT, MPNet and ALBERT, which are nearly all sentence models that OpenSearch offers. They are one network with small differences: look up, attention, two matrix products, some rounds of it. `ndarray` with `matrixmultiply` multiplies. There is no engine that runs any graph: such an engine (ONNX Runtime, `tract`, Candle) brings C++ or many crates, for operations that no model here uses. A model of another kind is refused with its name.
- **The files are OpenSearch's.** An archive has the weights as ONNX or TorchScript, and `tokenizer.json`. From ONNX, the numbers are read by their names and the graph only for what the names do not say (activation, epsilon, heads). TorchScript has its tensors in a pickle. A pickle is a program; the reader knows the few instructions that a list of tensors needs, runs none of the others, and calls nothing.
- **Own tokenizers.** WordPiece and Unigram, with the normalizers and the table of characters that SentencePiece makes. The `tokenizers` crate depends on crates that are no longer maintained, which `deny.toml` refuses. In 12,078 comparisons with the original, none was cut differently.
- **Off unless it has memory.** `ml.model_memory_mb` is what all models on a node may have together, 0 from the start. A model that does not fit fails to deploy with that reason, and the node keeps running. The image has no model.
- **A task does the work.** `_register` and `_deploy` answer with a `task_id`, as in OpenSearch. A node that restarts notes that its unfinished tasks failed.
- **Each node has its own copy.** The registry is part of the cluster's metadata; files are not. A node that is asked for a deployed model that it does not have in memory loads it, and fetches the archive when the disk does not have it either: in `<data_dir>/_ml/models/<sha256>/`. The hash was written down by the first node, so all run the same model.
- **Where archives may come from.** `plugins.ml_commons.allow_registering_model_via_url` is `false` and `trusted_url_regex` applies, as in OpenSearch. Private addresses need `plugins.ml_commons.connector.private_ip_enabled`. Every redirect, at most five, is checked as the first address was. `file://` reads below `ml.model_path` only. Pretrained models come from `ml.model_repository`, which only the operator can set, so it may be a mirror in a private network.
- **The files of models are not encrypted** with the rest of `data_dir` (ADR 0160): they came from elsewhere, and are read in parts. What the registry knows is encrypted. Turning encryption on left `_ml`, `_alerting`, `_notifications` and `async_searches` readable, with the keys of models in them; it no longer does.
- **One turn for each processor, for each text.** A long `_bulk` gets into the queue text by text, so a search that comes later waits for a few texts, not for all of them.

## Consequences

- Vectors are within a millionth of those of PyTorch and ONNX Runtime. All numbers are `f32`; quantized and half-precision files are refused.
- The first call after a restart loads the model, 0.4 seconds for MiniLM on our machine.
- Models trained with a prefix (`query_prefix`, `passage_prefix`) get the right one from `text_embedding` and `neural` without configuration.
- **Documented divergences.** A model that runs here is never deployed by a call, as in OpenSearch, whatever `model_auto_deploy.enable` says. `content_type` for a model without prefixes is ignored, not refused. `return_bytes` is a 400. `model_max_length` in `all_config` has no effect: the limit of `tokenizer.json` holds. A deployment is not planned over nodes: every node can answer. Uploading in chunks is not there: use a URL or a file.
- `TEXT_SIMILARITY` came with reranking (ADR 0343); `SPARSE_ENCODING` comes with sparse search. `TEXT_EMBEDDING` with BPE tokenizers (RoBERTa's own; not XLM-R's) is refused by name.
