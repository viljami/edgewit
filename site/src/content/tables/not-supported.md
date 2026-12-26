| Area | Missing |
|---|---|

| Queries | `script_score` with `painless`, `template` and the deprecated `common`; `value_type: bitmap` in `terms` |

| Search body | sections of `ext` other than `rerank`; a stored template in `collate`; `explain` in `inner_hits`; `_script` in `sort` |

| Search URL | `suggest_field`, `phase_took`, `cancel_after_time_interval`, `verbose_pipeline` |

| [Search pipelines](../../guides/search-pipelines/) | `script`, `retrieval_augmented_generation`, counts in `_nodes/stats` |

| Bucket aggregations | `script` in `diversified_sampler`; `significant_terms`, `significant_text` and samplers under `nested`; `top_hits` in a sampler; `geohash_grid` and `geotile_grid` on a `geo_shape` |

| Metric aggregations | `scripted_metric`; `hdr` in `percentiles` and `percentile_ranks`; `script` in `weighted_avg`; the `holt` models of `moving_avg` |

| Field types | trained models (`model_id`) in `knn_vector`; sorting and `docvalue_fields` on ranges such as `date_range`; `derived`, `semantic`, `sparse_vector`, `star_tree` |

| Mapping parameters | a `fielddata_frequency_filter` that leaves words out; `index_options: freqs` on `keyword` |

| Analysis and scores | the filters `condition` and `predicate_token_filter`, and `similarity` of `type: scripted`, which need scripts |

| Index APIs | `_cat/pit_segments`; `slice` in `_search_shards` |

| Cluster APIs | `detailed` in `_cat/segment_replication`; the cluster state in a repository (`cluster.remote_store.state.enabled`), `remote_store.compatibility_mode` |

| Scripts | Painless everywhere, also in `_scripts`, which keeps [search templates](../../guides/search-templates/); pipeline aggregations take a subset |

| Copying data | Repositories other than `fs`, `s3`, `azure` and `gcs` |

| ISM | the actions `search_only`, `stop_replication` and `convert_index_to_remote` |

| SQL and PPL | Window functions, full-text functions such as `match`; PPL commands not listed above |

| Security | Revocation lists of client certificates; `api/securityconfig`, `allowlist`, `nodesdn`, `ssl`, `cache`; `collapse`, suggesters, scripts and [some aggregations](../../guides/users-and-roles/#field-masking) on a masked field (403) |

| Notifications to Amazon SNS and SES | `sns`, `ses_account` (406); the other [channels](../../guides/notifications/) work |

| Alerting | `doc_level_monitor`, PPL and composite monitors, findings, comments, destinations, script `params`; the other [monitors](../../guides/alerting/) work |
| Neural search | the processor `text_image_embedding`, `sparse_vector` and `semantic` fields, the analyzer `mbert-uncased`; [search by meaning](../../guides/semantic-search/) and [`neural_sparse`](../../guides/sparse-search/) work |

| ML Commons | models in the node other than [embedding models like BERT](../../guides/models-inside-edgewit/), uploads in chunks, `_batch_predict`, streams, `_stats`, `_profile`, `_train`, `_execute` of algorithms; the `retention_policy` of [memory containers](../../guides/agent-memory/); `output_processors` and `mcp_connectors` of [agents](../../guides/agents/); [models over the network](../../guides/models/) work |
| [Anomaly detection](../../guides/anomaly-detection/) | `_suggest`, insights, `source_type: PPL`, indices of other clusters, `flatten_custom_result_index`, the settings `plugins.anomaly_detection.*`; forecasting |
| [Learning to rank](../../guides/learning-to-rank/) | `script_feature`, `/_plugins/_ltr/{node}/stats` |
| Other plugins | the models and statistics of k-NN; the aggregation `scripted_metric` in [transforms](../../guides/transforms/) |
