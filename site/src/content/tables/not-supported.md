| Area | Missing |
|---|---|

| Queries | `script_score`, `terms_set`, `more_like_this`, `intervals`, `span_*`, `geo_polygon`, `geo_shape`, k-NN and neural queries; a scoring `rewrite` |

| Search body | `ext`; `collate` in `suggest`; `explain` in `inner_hits`; `nested`, `_geo_distance` and `_script` in `sort` |

| Bucket aggregations | `ip_range`, `geohash_grid`, `significant_terms`, `rare_terms`, `sampler`, `adjacency_matrix`, `auto_date_histogram`, `variable_width_histogram` |

| Metric aggregations | `scripted_metric`; `hdr` in `percentiles` and `percentile_ranks`; `script` in `weighted_avg`; the `holt` models of `moving_avg` |

| Field types | `geo_shape`, `flat_object`, `binary`, `match_only_text`, `wildcard`, `knn_vector` |

| Analysis | the filters `condition`, `predicate_token_filter`, `min_hash`, `delimited_payload`, `delimited_term_freq`, `type_as_payload`, `concatenate_graph`, `dictionary_decompounder`, `hyphenation_decompounder`, `hunspell`, `dutch_stem`, `french_stem`, `german_stem`, `russian_stem`; the `light_` and `minimal_` stemmers of most languages, `kstem`; the tokenizers `classic` and `uax_url_email`; the `snowball` analyzer; word lists from files (`*_path`) |

| Index APIs | legacy `_template`, `_segments`, `_search_shards`, `_termvectors`, `/{index}/_source/{id}` |

| Cluster APIs | `detailed` in `_cat/segment_replication`; the cluster state in a repository (`cluster.remote_store.state.enabled`), `remote_store.compatibility_mode` |

| Scripts | Painless everywhere, `_scripts`, search templates; pipeline aggregations take a subset |

| Copying data | Repositories other than `fs`, `s3`, `azure` and `gcs` |

| ISM | the actions `allocation`, `shrink`, `alias`, `notification`, `rollup`, `transform`, `search_only`, `stop_replication` and `convert_index_to_remote` |

| SQL and PPL | both in a cluster; date functions; expressions in `WHERE`, `GROUP BY` and `ORDER BY`; PPL commands not listed above |

| Security | LDAP, OIDC, SAML and client certificates; `api/securityconfig`, `allowlist`, `nodesdn`, `ssl`, `cache`; aggregations and sorts on a masked field (403); the `COMPLIANCE_EXTERNAL_CONFIG` event |

| Notifications to Amazon SNS and SES | `sns`, `ses_account` (406); the other [channels](../../guides/notifications/) work |

| Alerting | `doc_level_monitor`, PPL and composite monitors, findings, comments, destinations, script `params`; the other [monitors](../../guides/alerting/) work |
| Other plugins | anomaly detection, k-NN, ML Commons, transforms, asynchronous search |
