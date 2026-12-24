# 0076. Audit logs as OpenSearch's security plugin has them

Status: accepted. Spec §6 (Security). Builds on ADR 0032 (users and roles) and 0040 (document- and field-level
security). Milestone 1 of the security plan below.

## Context

With users and roles (ADR 0032) Edgewit decides who may do what, but it kept no record of it: failed logins went to the
server log at `warn`, and nothing else. A device that several people and services write to needs to answer "who
tried what, and was it allowed" after the fact, and compliance asks for it. OpenSearch's security plugin answers with
its audit log: events with fixed categories and field names, written to a daily `security-auditlog-*` index or
elsewhere, configured in `audit.yml` and through `_plugins/_security/api/audit`. Dashboards and existing queries read
those field names, so Edgewit follows them.

## The security plan

The rest of the security plugin, in milestones, each usable alone:

1. **Audit log** (this ADR).
2. **Compliance audit**, in three parts. First, reads and writes of watched indices and fields (`COMPLIANCE_DOC_*`,
   below, in 3.44.0). Second, changes to the security configuration (`COMPLIANCE_INTERNAL_CONFIG_WRITE`) and to
   cluster and index settings (`CLUSTER_SETTINGS_CHANGED`, `INDEX_SETTINGS_CHANGED`), below. Third, the `webhook` and
   `external_opensearch` sinks (below, in 3.45.0), and `COMPLIANCE_EXTERNAL_CONFIG` (below, in 10.0.0); `resolve_bulk_requests` is left for
   later.
3. **Field masking**: `masked_fields`, hashed or replaced by regular expression (3.45.0, ADR 0040).
4. **API keys**: `_plugins/_security/api/apitokens` and `Authorization: ApiKey` (OpenSearch 3.7; 3.45.0, ADR 0089).
5. **Document- and field-level security in a cluster**: the coordinating node sends the user and its mapped roles with
   each shard request over the mutual-TLS transport, as OpenSearch carries it in the thread context (3.45.0, ADR 0040).
6. **Tenants**: `tenants.yml`, `api/tenants`, the `securitytenant` header and Dashboards' private and global tenants
   (ADR 0091, 3.45.0).

## Decision

**The model is the plugin's, in `edgewit-security::audit`.** `audit.yml` (`_meta: {type: audit, config_version: 2}`,
then `config:` with `enabled`, `audit` and `compliance`) is read with the plugin's fields and defaults, an unknown
field or category refused. Without a file Edgewit starts with the `audit.yml` OpenSearch ships (copied unchanged):
`AUTHENTICATED`, `GRANTED_PRIVILEGES` and the settings categories disabled, `kibanaserver` ignored. The deprecated
per-layer lists keep the plugin's rules: `disabled_categories` takes its default only when none of the three lists is
given, and a per-layer list takes the old per-layer default only when only per-layer lists are given. `[NONE]` empties
a list. `body_logging_exclusions` and `action_groups` are accepted and dropped, as the plugin replaces them with node
settings. The compliance settings are kept and shown; the document events among them are recorded as below.

**Where events go is a node setting**, as `plugins.security.audit.type` is: `security.audit.type` (or OpenSearch's
variable) is `none` (default, as in OpenSearch: nothing is recorded), `internal_opensearch`, `external_opensearch`, `webhook`, `debug` or `log4j`.
`internal_opensearch` writes to `security.audit.index` (`plugins.security.audit.config.index`, default
`'security-auditlog-'YYYY.MM.dd`, a Joda date pattern in UTC), created with one shard and `auto_expand_replicas: 0-1`
as the plugin creates it, through the node's own API (the coordinating API in a cluster) and without the security
layer, so the sink never audits itself. `debug` prints one JSON line per event; `log4j` writes one to the server log
under the target `audit`. Other types (`internal_opensearch_data_stream`, `kafka`, `noop`, a class name) stop startup.

`external_opensearch` writes the same daily index on another cluster through its `_bulk` API, refreshed at once as
the plugin's client refreshes: `security.audit.http_endpoints` (`host:port`, a scheme stripped, default
`localhost:9200`) are tried in order until one takes the batch; `enable_ssl` speaks HTTPS, trusting
`pemtrustedcas_filepath` (else the system's authorities), checking the host name unless `verify_hostnames` is off,
and showing `pemcert_filepath` and `pemkey_filepath` with `enable_ssl_client_auth`; `username` and `password` send
basic authentication. Each index is created first, once per process, with the internal sink's settings, so an
Edgewit cluster, which does not create indices on write, takes the events too; a refused creation is only logged.
`webhook` sends one request per event to `security.audit.webhook.url` in `webhook.format`, as the plugin's
`WebhookSink`: `URL_PARAMETER_GET` (a `GET` with the fields as query parameters), `URL_PARAMETER_POST` (the same as a
`POST` with no body), `TEXT` (default; `field: value` lines, `text/plain`), `JSON` (the event) or `SLACK`
(`{"text": …}` with the lines of `TEXT`), with `username` and `password` as basic authentication, trusting
`webhook.ssl.pemtrustedcas_filepath` (else the system's authorities) or anything with `webhook.ssl.verify: false`.
Only a `200` is a success, within five seconds. Settings are read from `security.audit.*` or OpenSearch's
`plugins.security.audit.config.*` variables; the password and the webhook URL (a Slack URL holds its token) are never
echoed in an error. Events wait in a bounded queue of 100,000 (the plugin's `max_queue_len`) and are written in batches off
the request path; a full queue drops an event with a warning instead of holding up the request. Events that cannot be
written go to the server log, as the plugin's fallback sink takes them.

**Events.** Every event has the plugin's common fields (`audit_format_version: 4`, `audit_category`, `@timestamp` as
`yyyy-MM-dd'T'HH:mm:ss.SSS+00:00`, `audit_node_*`, `audit_cluster_name`, `audit_request_layer`,
`audit_request_origin`) and, where they apply, `audit_request_remote_address`, `audit_request_effective_user`,
`audit_request_user_roles`, `audit_request_auth_method` (`basic`) and `audit_request_body`.

- `FAILED_LOGIN` (REST): a wrong password, an unknown user, a malformed header, or no credentials, whose user is
  `<NONE>` as in the plugin. `AUTHENTICATED` (REST): every signed-in request. Both carry the REST fields
  (`audit_rest_request_path`, `_method`, `_params`, `_headers`, `audit_request_user_agent`).
- Edgewit has no transport layer of its own for client requests, so it records its permission checks as the plugin
  records them on its transport layer for a request from REST (layer `TRANSPORT`, origin `REST`):
  `MISSING_PRIVILEGES` and `GRANTED_PRIVILEGES` with `audit_request_privilege` (the action the request runs),
  `audit_transport_request_type` (`SearchRequest`, …, for the actions a table knows), `audit_trace_indices` and
  `audit_trace_resolved_indices`; `INDEX_EVENT` for a granted `indices:admin/*` action. A refused item of a `_bulk`
  (`indices:data/write/bulk[s]`, `BulkShardRequest`), `_mget` or `_msearch`, a refused index of `_reindex`,
  `_aliases`, SQL or PPL, and another user's scroll are each one `MISSING_PRIVILEGES` event.
- The security REST API's own access check is recorded on the REST layer, as the plugin does: `MISSING_PRIVILEGES`
  with the refusal as its privilege, or `GRANTED_PRIVILEGES`.
- Filters as the plugin's `checkRestFilter` and `checkTransportFilter`: `enabled`, `enable_rest`,
  `enable_transport`, `ignore_users`, `ignore_requests` (REST paths for REST events; actions and request types for
  transport events), the disabled categories, and `internal:` actions never. `Authorization` is left out while
  `exclude_sensitive_headers` is on, and `ignore_headers` and `ignore_url_params` take patterns. A body with
  `password` on the account and internal users endpoints is `__SENSITIVE__`. Indices are named unless both
  `resolve_indices` and `log_request_body` are off.
- While a request runs, its audit scope is a task-local, so the code that refuses a bulk item or a scroll records its
  event without the request being passed down. A body is read for an event only when one will show it: before the
  request runs when `AUTHENTICATED` or `GRANTED_PRIVILEGES` is on or the body is checked item by item (it is read
  whole then anyway), and after a refusal otherwise. With the default configuration an allowed request costs no copy.

**The audit REST API** (`GET /_plugins/_security/api/audit`, `PUT …/audit/config`, `PATCH …/audit`) answers as the
plugin's `AuditApiAction`: `{"_readonly": [], "config": {…}}`, `'config' updated.`, `Resource updated.`, its
`invalid_keys` and `Wrong datatype` errors, `Could not parse content of request.` for a body that is not an audit
configuration or disables a category the layer cannot record, and 501 for `POST` and `DELETE`. It needs REST API
access (`security.restapi_roles_enabled`) or `restapi:admin/audit`. With `security.source = "api"` the configuration
is stored in `data_dir/_security/audit.json`, seeded on its first start from `audit.yml`, and a change takes effect at
once; with `files`, `audit.yml` is read at every start and the API only reads. In a cluster every node reads the same
`audit.yml`, as with the other files.

## Compliance events of documents (milestone 2, first part)

Recorded as the plugin's `ComplianceConfig`, indexing listener and read callback record them, with
`compliance.enabled` on and `audit_request_layer` left out, as the plugin leaves it out of compliance events:

- `COMPLIANCE_DOC_WRITE` for each document a request writes or deletes in an index of `write_watched_indices`, unless
  the user is one of `write_ignore_users` (default `kibanaserver`): `audit_trace_doc_id`, `audit_trace_indices`,
  `audit_trace_resolved_indices`, `audit_trace_shard_id`, `audit_compliance_doc_version` and
  `audit_compliance_operation` (`CREATE`, `UPDATE` or `DELETE`). The event shows the new source (the old one for a
  delete) as `audit_request_body`, or with `write_log_diffs` the change as a JSON Patch in
  `audit_compliance_diff_content` and `audit_compliance_diff_is_noop`, computed as zjsonpatch computes it (a delete
  shows the removed values), or neither with `write_metadata_only`. A delete of a missing document, a write that
  changed nothing and a refused write are not recorded.
- The primary shard sees each write with its source before and after, under its lock, through a watcher the server
  sets on the engine (`edgewit-core::shard::watch`); the watcher asks the request's audit scope whether the index is
  watched, so an unwatched write costs one check. The scope follows the request into the blocking threads that write,
  and into the task of a `wait_for_completion=false` request. Writes with no request behind them (ISM, a replica
  applying the primary's records) are not recorded, as the plugin records none without a user.
- `COMPLIANCE_DOC_READ` for each document a get, `_mget`, search, `_msearch` or scroll returns with fields that
  `read_watched_fields` watches in its index (index pattern to field patterns, matched against flattened names such as
  `address.city` and `tags[0]`, as `JsonFlattener` names them), unless the user is one of `read_ignore_users`: the
  watched fields and their values as text in `audit_request_body`, or only `{"field_names": […]}` with
  `read_metadata_only`. The response is read for it only when some field is watched and the user is not ignored, so
  source filtering and field-level security apply as they do before the plugin's read callback.
- The audit log's index of the day is never watched.

## Compliance events of configuration and settings (milestone 2, second part)

- `COMPLIANCE_INTERNAL_CONFIG_WRITE` with `compliance.internal_config` on (as in the shipped `audit.yml`), unless the
  user is one of `write_ignore_users`: one event for each security configuration type a change through the security
  REST API or the audit API changed (`internalusers`, `roles`, `rolesmapping`, `actiongroups`, `audit`), as the plugin
  records the write of that type's document in its security index. `audit_trace_indices` is `.opendistro_security`,
  `audit_trace_doc_id` the type and `audit_trace_shard_id` 0, with no layer. The body is the type's whole document with
  `_meta`, or the JSON Patch from the old one with `write_log_diffs`, or neither with `write_metadata_only` (as the
  shipped file has it). Password hashes in it show as `__HASH__`, as the plugin hides bcrypt, PBKDF2 and Argon2 hashes.
- `CLUSTER_SETTINGS_CHANGED` for `PUT _cluster/settings` and `INDEX_SETTINGS_CHANGED` for `PUT {index}/_settings`, when
  the request is granted and the category is enabled (both are disabled in the shipped file): transport layer,
  `audit_transport_action` and `audit_transport_request_type` (`ClusterUpdateSettingsRequest`,
  `UpdateSettingsRequest`), the user, the indices, and `audit_settings_changes`, a list of `setting`, `old_value`,
  `new_value`, `scope` (`persistent`, `transient` or `index`) and `operation` (`set` or `removed`). The values of a
  setting whose name holds `password`, `secret` or `token` show as `***REDACTED***`.

## The configuration a node started with (milestone 2, third part)

With `compliance.external_config` on (off in the shipped `audit.yml`), a node records `COMPLIANCE_EXTERNAL_CONFIG` once
per process: at its start, or when a change of the audit configuration first turns the event on. OpenSearch 3.10.1 does
the same: it recorded the event after the change and after a restart, and none when the setting went off and on again.

- The event has the node's fields and `audit_request_body` only: no origin, layer or user, since no request caused it.
- The body is `{"external_configuration": {…}}` with `opensearch_yml` (the settings from the file and the environment,
  nested, every value as text), `os_environment`, `java_properties` (empty) and `sha256_checksum`, over what the event
  shows. Equal checksums mean equal settings and environments, except for hidden values.
- **Secrets are hidden**, as `***REDACTED***`: a value whose name holds `pass`, `secret`, `token`, `key`, `salt`,
  `credential`, `webhook` or `authorization`; a value with `password=`, `secret=` or `token=` in it; a URL with a login; a
  PEM private key. The list hides too much (`encryption.key_file` is only a path) rather than too little. The text is
  built from the redacted values when the configuration is loaded, so no other part of the server holds an unredacted
  copy for it.
- The event comes before a new cluster takes writes. `internal_opensearch` therefore tries again each second, up to 60
  times, while the cluster answers 503, and only then writes the event to the server log. Later events wait in the queue.

## Documented divergences

- `audit_rest_request_params` holds the query parameters only; OpenSearch adds the path's named parameters (`index`).
- Header names are lowercase, as OpenSearch's are for HTTP/2.
- Privilege events have no `audit_trace_task_id`, `audit_transport_headers` or `audit_trace_doc_types`.
- `SSL_EXCEPTION`, `BAD_HEADERS` and `OPENDISTRO_SECURITY_INDEX_ATTEMPT` are never recorded: Edgewit has no internal
  headers to spoof and no security index, and a failed TLS handshake ends before HTTP.
- A client blocked after failed logins (ADR 0033) is refused without an event, as the plugin refuses it.
- `resolve_bulk_requests: true` is kept but records one event per refused item only, as with `false` (milestone 2).
- In a cluster, a write whose primary is on another node is not recorded as `COMPLIANCE_DOC_WRITE` yet: the forwarded
  write does not carry the user (milestone 5 carries it).
- A read event is built from the response: documents of `inner_hits` and `top_hits`, and `docvalue_fields`, are not
  read events, and number values are shown as JSON writes them (`2.5`, where the plugin's `BigDecimal` keeps `2.50`).
- When an array has several longest common subsequences with its new value, a diff may list other operations than
  zjsonpatch for the same change.
- `COMPLIANCE_INTERNAL_CONFIG_READ` is never recorded: Edgewit has no security index for a user to read, and the
  plugin records only those reads.
- `COMPLIANCE_EXTERNAL_CONFIG` hides what may be a secret, and its `java_properties` are empty. The plugin shows every
  setting and variable, the initial admin password among them.
- A webhook or external cluster setting that cannot work (a webhook type without a URL, a user without a password, a
  client certificate missing, an unknown format) stops startup; the plugin logs it and drops or falls back.
- `TEXT` and `SLACK` show a field that is not a string as JSON, where the plugin prints the Java object
  (`[Ljava.lang.String;@…` for the indices); `SLACK` escapes the text as JSON, where the plugin sends it unescaped.
- `external_opensearch` sends a batch as one `_bulk`, where the plugin indexes each event with its own request. The
  `_content` forms of the PEM settings, `pemkey_password`, the JKS settings and `enabled_ssl_ciphers` /
  `enabled_ssl_protocols` are not taken: rustls's safe defaults apply.
- `INDEX_SETTINGS_CHANGED` shows the old values of the first index the request names, as the plugin does, flattened as
  `GET {index}/_settings` shows them.

## Consequences

- An operator can turn auditing on with one setting and read the events in Dashboards, Grafana or with a search, with
  the field names OpenSearch's documentation and dashboards use.
- No new dependency.
- With security off there is no audit log, as in OpenSearch's standard mode. Standalone audit logging (security off,
  settings through `_cluster/settings`) is not planned.
