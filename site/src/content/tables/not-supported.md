| Area | Missing |
|---|---|

| Queries | `script_score` with `painless`, `template` and the deprecated `common`; `value_type: bitmap` in `terms` |

| Search body | sections of `ext` other than `rerank`, `ml_inference`, `ubi` and `generative_qa_parameters`; a stored template in `collate`; `explain` in `inner_hits`; `_script` in `sort` |

| Search URL | `verbose_pipeline` |

| [Search pipelines](../../guides/search-pipelines/) | `script`, `hybrid_score_explanation`, `agentic_query_translator`, `agentic_context`, counts in `_nodes/stats` |

| Bucket aggregations | `script` in `diversified_sampler`; `significant_terms`, `significant_text` and samplers under `nested` |

| Metric aggregations | `scripted_metric`; `script` in `weighted_avg`; the `holt` models of `moving_avg` |

| Field types | sorting and `docvalue_fields` on ranges such as `date_range`; `derived`, `semantic`, `sparse_vector`, `star_tree` |

| Mapping parameters | `recovery_source_enabled` and `recovery_source_excludes` in `_source`; a `fielddata_frequency_filter` that leaves words out; `index_options: freqs` on `keyword` |

| Analysis and scores | the filters `condition` and `predicate_token_filter`, and `similarity` of `type: scripted`, which need scripts |

| Index APIs | Tiers (`_tier`), ingestion from Kafka and Kinesis |

| Cluster APIs | The settings `grouping`, `exporter`, `excluded_indices`, `filter_by_mode` and `recommendations` of query insights; `detailed` in `_cat/segment_replication`; the cluster state in a repository (`cluster.remote_store.state.enabled`), `remote_store.compatibility_mode` |

| Scripts | Painless everywhere, also in `_scripts`, which keeps [search templates](../../guides/search-templates/), and `_scripts/painless/_execute`; pipeline aggregations take a subset |

| Copying data | Repositories other than `fs`, `s3`, `azure` and `gcs` |

| ISM | the actions `search_only`, `stop_replication` and `convert_index_to_remote` |

| SQL and PPL | Window frames (`ROWS BETWEEN`), `NTILE`, `LAG` and `LEAD`, which OpenSearch's SQL does not have either; search terms after PPL's `source=`; [PPL's commands that train models](../../guides/ppl/#what-does-not-work-yet), `ml`, `kmeans` and `ad`; an explanation of a `JOIN`, a subquery, a window function, a PPL query with a second search, `SHOW` or `DESCRIBE`; conditions of PPL with a search in brackets; making data sources; the settings `plugins.sql.*`, `plugins.ppl.*` and `plugins.query.*` other than [these](../../guides/sql/#limits-and-defaults) |

| Security | Revocation lists of client certificates; `api/nodesdn`; `collapse`, suggesters, scripts and [some aggregations](../../guides/users-and-roles/#field-masking) on a masked field (403) |

| Notifications to Amazon SNS and SES | `sns`, `ses_account` (406); the other [channels](../../guides/notifications/) work |

| Alerting | PPL monitors, destinations, script `params`; the other [monitors](../../guides/alerting/) work |
| Neural search | the processor `text_image_embedding`, `sparse_vector` and `semantic` fields, the analyzer `mbert-uncased`; [search by meaning](../../guides/semantic-search/) and [`neural_sparse`](../../guides/sparse-search/) work |

| ML Commons | models in the node other than [embedding models like BERT](../../guides/models-inside-edgewit/), `_batch_predict`, `_train`, `_train_predict` and `_execute` of algorithms such as k-means; `output_processors` and `mcp_connectors` of [agents](../../guides/agents/); [models over the network](../../guides/models/) work |
| [Anomaly detection](../../guides/anomaly-detection/) | `_suggest`, insights, `source_type: PPL`, indices of other clusters, `flatten_custom_result_index`, the settings `plugins.anomaly_detection.*`; forecasting |
| [Learning to rank](../../guides/learning-to-rank/) | `script_feature` |
| [Flow Framework](../../guides/set-up-in-one-go/) | the `use_case` templates `multimodal_search`, `multimodal_search_with_bedrock_titan`, `agentic_search_with_flow_agent`, `agentic_search_with_conversational_agent` and `conversational-search-with-bedrock-rag-tool`; `filter_by_backend_roles` |
| Other plugins | threat intelligence, ready-made rules and the alerts of correlation rules of [security analytics](../../guides/security-analytics/); the aggregation `scripted_metric` in [transforms](../../guides/transforms/) |
