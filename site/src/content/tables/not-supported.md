| Area | Missing |
|---|---|

| Queries | `match_none`, `boosting`, `dis_max`, `function_score`, `script_score`, `terms_set`, `more_like_this`, `intervals`, `span_*`, `geo_polygon`, `geo_shape`, k-NN and neural queries; `multi_match` types `cross_fields`, `phrase_prefix` and `bool_prefix`; a scoring `rewrite` |

| Search body | `post_filter`, `rescore`, `suggest`, `min_score`, `terminate_after`, `indices_boost`, `profile`, `ext` |

| Bucket aggregations | `filter`, `global`, `missing`, `ip_range`, `geohash_grid`, `significant_terms`, `rare_terms`, `sampler`, `adjacency_matrix`, `auto_date_histogram`, `variable_width_histogram`; `include` and `exclude` in `terms` |

| Metric and pipeline aggregations | `percentile_ranks`, `weighted_avg`, `median_absolute_deviation`, `geo_bounds`, `scripted_metric`; `bucket_sort`, `bucket_selector`, `serial_diff`, `min_bucket`, `max_bucket`, `avg_bucket`, `sum_bucket`, `stats_bucket` |

| Field types | `geo_shape`, `flat_object`, `scaled_float`, `half_float`, `unsigned_long`, `date_nanos`, `binary`, `alias`, `match_only_text`, `wildcard`, `knn_vector` |

| Analysis | custom analyzers, normalizers, char filters, 5 of the 35 language analyzers |

| Index APIs | legacy `_template`, `_shrink`, `_split`, `_clone`, `_segments`, `_search_shards`, `_termvectors`, `/{index}/_source/{id}` |

| Cluster APIs | `_cluster/stats`, `level=shards` in health, `_cat/fielddata`, `_cat/nodeattrs` |

| Scripts | Painless everywhere, `_scripts`, search templates; `moving_fn` and `bucket_script` take arithmetic |

| Copying data | `_reindex` from a remote; repositories other than `fs`, `s3`, `azure` and `gcs`; searchable snapshots |

| ISM | actions other than `rollover`, `delete` and `snapshot` |

| SQL and PPL | both in a cluster; date functions; expressions in `WHERE`, `GROUP BY` and `ORDER BY`; PPL commands not listed above |

| Security | LDAP, OIDC, SAML, JWT and client certificates; `api/securityconfig`, `allowlist`, `nodesdn`, `ssl`, `cache`; aggregations and sorts on a masked field (403); the `COMPLIANCE_EXTERNAL_CONFIG` event |

| Other plugins | alerting, notifications, anomaly detection, k-NN, ML Commons, transforms, asynchronous search |
