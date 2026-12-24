| Area | Missing |
|---|---|

| Queries | `script_score` with `painless`, `terms_set`, `more_like_this`, `intervals`, `span_*`, `neural` and `hybrid`; a scoring `rewrite` |

| Search body | `ext`; `collate` in `suggest`; `explain` in `inner_hits`; `nested`, `_geo_distance` and `_script` in `sort` |

| Search URL | `suggest_field`, `phase_took`, `cancel_after_time_interval`, `verbose_pipeline` |

| [Search pipelines](../../guides/search-pipelines/) | `script`, processors that ask a model (`rerank`, `ml_inference`), `phase_results_processors`, counts in `_nodes/stats` |

| Bucket aggregations | `children`, `parent`; `script` in `diversified_sampler`; `significant_terms`, `significant_text` and samplers under `nested`; `top_hits` in a sampler; `geohash_grid` and `geotile_grid` on a `geo_shape` |

| Metric aggregations | `scripted_metric`; `hdr` in `percentiles` and `percentile_ranks`; `script` in `weighted_avg`; the `holt` models of `moving_avg` |

| Field types | trained models (`model_id`) in `knn_vector`; sorting and `docvalue_fields` on ranges such as `date_range`; `derived`, `join`, `percolator`, `rank_feature`, `rank_features`, `search_as_you_type`, `semantic`, `sparse_vector`, `star_tree`, `xy_point`, `xy_shape` |

| Mapping parameters | a `fielddata_frequency_filter` that leaves words out; `index_options: freqs` on `keyword` |

| Analysis | the filters `condition`, `predicate_token_filter`, `min_hash`, `delimited_payload`, `delimited_term_freq`, `type_as_payload`, `concatenate_graph`, `hyphenation_decompounder`, `hunspell`; word lists from files (`*_path`) |

| Index APIs | payloads in `_termvectors`; `_rank_eval`, `_cat/pit_segments`; `slice` in `_search_shards` |

| Cluster APIs | `detailed` in `_cat/segment_replication`; the cluster state in a repository (`cluster.remote_store.state.enabled`), `remote_store.compatibility_mode` |

| Scripts | Painless everywhere, also in `_scripts`, which keeps [search templates](../../guides/search-templates/); pipeline aggregations take a subset |

| Copying data | Repositories other than `fs`, `s3`, `azure` and `gcs` |

| ISM | the actions `allocation`, `shrink`, `alias`, `notification`, `rollup`, `transform`, `search_only`, `stop_replication` and `convert_index_to_remote` |

| SQL and PPL | both in a cluster; date functions; expressions in `WHERE`, `GROUP BY` and `ORDER BY`; PPL commands not listed above |

| Security | Kerberos and client certificates for users; `api/securityconfig`, `allowlist`, `nodesdn`, `ssl`, `cache`; aggregations and sorts on a masked field (403) |

| Notifications to Amazon SNS and SES | `sns`, `ses_account` (406); the other [channels](../../guides/notifications/) work |

| Alerting | `doc_level_monitor`, PPL and composite monitors, findings, comments, destinations, script `params`; the other [monitors](../../guides/alerting/) work |
| Other plugins | anomaly detection, ML Commons, the models and statistics of k-NN, transforms, asynchronous search |
