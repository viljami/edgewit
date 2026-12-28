# 0448: 24 settings of alerting, index policies, rollups and notifications

- Date: 2026-12-28
- Changes: [ADR 0195](0195-alerting.md), [ADR 0194](0194-notifications.md), [ADR 0073](0073-ism-snapshot-action.md), [ADR 0393](0393-rollup-jobs-like-opensearch.md)

## Context

These four plugins have settings that a cluster changes while it runs. Edgewit refused them as unknown: the limits were constants, and the interval of index
policies and the denied hosts of notifications were in its configuration alone.

## Decision

- **24 settings work as in OpenSearch**, with its checks and texts: nine of alerting, five of index policies, three of rollups and seven of notifications. The list
  is in the [spec](../spec.md).
- **A limit counts where OpenSearch counts it.** `max_triggers` and `action_throttle_max_value` are about monitors that are stored; `_execute` with a monitor in its
  body has neither. A workflow has the first alone.
- **`job_interval` wins over `ism.job_interval_secs` once somebody sets it.** Until then the configuration counts, whose default is five minutes, too. A change counts
  within five seconds.
- **`allow_list` is asked twice:** when a policy is stored, which is a 403 with a line of text, and before an action begins, which fails the policy on that index.
- **`restricted_index_pattern` has OpenSearch's default**, so `.kibana*` and two indices of older security and policy plugins get no policy, neither from `_add` nor
  from a template. An index that has one keeps it.
- **The denied hosts of the cluster setting come on top of those of the configuration.** In OpenSearch the setting replaces what the file says. An operator who
  denies a network in the file would not expect that a request opens it again.
- **Detectors keep their findings for 60 days** whatever alerting's settings say; in OpenSearch they have settings of their own.

## Differences that stay

- `allowed_config_types` never offers `sns` and `ses_account`, which Edgewit does not have.
- A denied host given as a name is compared with the name in the URL. OpenSearch looks the name up and compares addresses.
- Edgewit sends no mail for longer than 60 seconds, or the two HTTP timeouts together if that is more; a timeout of 0 or less is the default, not unlimited.
- Not taken, as Edgewit has nothing that they would change: how often histories roll over, `max_http_response_size` and `max_connections*`,
  `allow_running_on_red_cluster`, `jitter`, the history index of policies, and `default_items_query_count`, which OpenSearch does not read.
- Not taken yet: `filter_by_backend_roles` of each plugin, `plugins.rollup.search.search_source_indices`, and the old names that begin with `opendistro.`.
