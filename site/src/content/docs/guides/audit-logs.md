---
title: Audit logs
description: Record who signed in, what was refused, and who read or changed which documents and settings, in OpenSearch's audit log format.
---

Edgewit records who tried what, and whether it was allowed. Categories and field names are those of OpenSearch's security
plugin, so queries and dashboards made for its audit log work unchanged.

## Choose where events go

Nothing is recorded until you say where events go:

```bash
docker run -e plugins.security.audit.type=internal_opensearch ... edgewit
```

| `security.audit.type` | Where events go |
|---|---|
| `internal_opensearch` | A daily index, `security-auditlog-2026.12.21`, that you search like any other |
| `debug` | One JSON line per event on standard output |
| `log4j` | One JSON line per event in the server log, target `audit` |
| `external_opensearch` | The same daily index on another OpenSearch or Edgewit cluster |
| `webhook` | One HTTP request per event, for example to Slack |

To keep the audit log away from the people it watches, send it to another cluster. The settings are OpenSearch's
`plugins.security.audit.config.*`, here under `security.audit.*`:

```toml
[security.audit]
type = "external_opensearch"
http_endpoints = ["audit-1:9200", "audit-2:9200"]  # tried in order
enable_ssl = true
pemtrustedcas_filepath = "/etc/edgewit/audit-ca.pem"  # else the system's authorities
username = "auditwriter"
```

Give the password in `EDGEWIT_SECURITY__AUDIT__PASSWORD` (or `plugins.security.audit.config.password`), never in
the file. `verify_hostnames = false` accepts a certificate that does not name the host, and `enable_ssl_client_auth`
with `pemcert_filepath` and `pemkey_filepath` shows a client certificate. Edgewit creates each day's index first, so
an Edgewit cluster takes the events as well as an OpenSearch one.

A webhook gets one request per event, in the format the plugin names:

```bash
docker run -e plugins.security.audit.type=webhook \
  -e plugins.security.audit.config.webhook.format=slack \
  -e plugins.security.audit.config.webhook.url="$SLACK_WEBHOOK_URL" ... edgewit
```

| `webhook.format` | Request |
|---|---|
| `TEXT` (default) | `POST` of `field: value` lines |
| `JSON` | `POST` of the event |
| `SLACK` | `POST` of `{"text": ...}` with the lines of `TEXT` |
| `URL_PARAMETER_GET` | `GET` with the fields as query parameters |
| `URL_PARAMETER_POST` | `POST` with the fields as query parameters |

Only a `200` answer within five seconds counts; any other event goes to the server log instead, as with every
destination that cannot take it. `webhook.ssl.verify = false` trusts any certificate, and
`webhook.ssl.pemtrustedcas_filepath` names the authorities to trust.

## Settings

Set these in the config file, or in the environment under `EDGEWIT_SECURITY__AUDIT__…` or OpenSearch's
`plugins.security.audit.config.…` names. The `type` is `plugins.security.audit.type`.

| Setting (`security.audit.` in front) | Default | What it does |
|---|---|---|
| `type` | `none` | One of the destinations above |
| `index` | `'security-auditlog-'YYYY.MM.dd` | The audit index, a date pattern in UTC |
| `http_endpoints` | none | `external_opensearch`: the other cluster's nodes, tried in order |
| `enable_ssl`, `verify_hostnames` | `false`, `true` | HTTPS to them, and whether the certificate must name the host |
| `pemtrustedcas_filepath` | the system's | The certificate authorities to trust |
| `enable_ssl_client_auth`, `pemcert_filepath`, `pemkey_filepath` | off | A client certificate |
| `username`, `password` | none | The user there. Give the password in the environment, never in the file |
| `webhook.url`, `webhook.format` | none, `TEXT` | `webhook`: where, and in which format |
| `webhook.ssl.verify`, `webhook.ssl.pemtrustedcas_filepath` | `true`, the system's | Which certificates to trust |

## What is recorded

| Category | When |
|---|---|
| `FAILED_LOGIN` | A wrong password, an unknown user, or no credentials (the user is then `<NONE>`) |
| `MISSING_PRIVILEGES` | A refused request, the refused items of a `_bulk` on one shard, a refused item of an `_mget` or `_msearch`, another user's scroll, or a refused call to the security REST API |
| `INDEX_EVENT` | A granted index operation (`indices:admin/*`): creating or deleting an index, changing a mapping, … |
| `AUTHENTICATED` | Every signed-in request. Off by default |
| `GRANTED_PRIVILEGES` | Every allowed request. Off by default |

A refused search looks like this in the audit index:

```json
{
  "audit_category": "MISSING_PRIVILEGES",
  "audit_request_layer": "TRANSPORT",
  "audit_request_origin": "REST",
  "audit_request_effective_user": "grafana",
  "audit_request_user_roles": ["readall"],
  "audit_request_privilege": "indices:data/read/search",
  "audit_transport_request_type": "SearchRequest",
  "audit_trace_indices": ["secret"],
  "audit_trace_resolved_indices": ["secret"],
  "audit_request_remote_address": "192.0.2.7",
  "audit_request_body": "{\"query\":{\"match_all\":{}}}",
  "@timestamp": "2026-12-21T06:10:12.123+00:00"
}
```

## Choose what is recorded

Put an `audit.yml` next to the other files in `security.config_dir`, in OpenSearch's format. Without the file, Edgewit uses the one OpenSearch ships:

```yaml
_meta:
  type: "audit"
  config_version: 2
config:
  enabled: true
  audit:
    disabled_categories: [AUTHENTICATED, GRANTED_PRIVILEGES]
    ignore_users: [kibanaserver, fluent-bit]
    ignore_requests: ["indices:data/read/*", "/_cluster/health"]
    log_request_body: true
    ignore_headers: ["/(?i)cookie/"]
```

`resolve_bulk_requests: true` records each operation of a `_bulk` by itself (39.2.0): who wrote or deleted which document, by its
`audit_trace_doc_id`, with its own document as the body. Without it, a `_bulk` is one granted request, and one refused one for each
shard the user may not write to. That is an event for each document you index: keep it to the users and indices you have to watch.

`ignore_requests` takes actions and request types for refused and granted requests, and paths for logins.
`Authorization` headers are never recorded while `exclude_sensitive_headers` is on (the default), and a body with a
password sent to the account or user endpoints is recorded as `__SENSITIVE__`.

Change the configuration at runtime with the audit API, as an admin:

```bash
curl -u 'admin:changeme-Correct-Horse-7' localhost:9200/_plugins/_security/api/audit
curl -u 'admin:changeme-Correct-Horse-7' -X PATCH localhost:9200/_plugins/_security/api/audit \
  -H 'Content-Type: application/json' \
  -d '[{"op": "replace", "path": "/config/audit/disabled_categories", "value": ["AUTHENTICATED"]}]'
```

With `security.source = "api"` the change is stored and applies at once; with `files`, edit `audit.yml` and restart.
The audit index needs a role that may read it, as any index does: give `security-auditlog-*` only to the people who
review it.

## Compliance: who read and changed which documents

The `compliance` block of `audit.yml` records the documents themselves, as OpenSearch's compliance logging does. Name
the indices whose writes are recorded and the fields whose reads are:

```yaml
config:
  enabled: true
  compliance:
    enabled: true
    write_watched_indices: ["patients-*"]
    write_log_diffs: true
    write_metadata_only: false
    read_watched_fields:
      "patients-*": ["ssn", "address.*"]
    read_metadata_only: false
```

Every document written or deleted in `patients-*` is then a `COMPLIANCE_DOC_WRITE` event with its id, version and
`audit_compliance_operation` (`CREATE`, `UPDATE` or `DELETE`). It shows the new source, or with `write_log_diffs` only
what changed, as a JSON Patch:

```json
{
  "audit_category": "COMPLIANCE_DOC_WRITE",
  "audit_request_effective_user": "registrar",
  "audit_trace_indices": ["patients-2026"],
  "audit_trace_doc_id": "17",
  "audit_compliance_operation": "UPDATE",
  "audit_compliance_doc_version": 4,
  "audit_compliance_diff_is_noop": false,
  "audit_compliance_diff_content": "[{\"op\":\"replace\",\"path\":\"/address/city\",\"value\":\"Oulu\"}]"
}
```

Every document a get, `_mget`, search, `_msearch` or scroll returns with a watched field is a `COMPLIANCE_DOC_READ`
event with the values of the watched fields it returned (only their names with `read_metadata_only: true`). Nested
fields are named as `address.city`, array elements as `tags[0]`. `write_metadata_only: true` leaves the sources out of
write events. `write_ignore_users` and `read_ignore_users` (default `kibanaserver`) are never recorded.

### Security and settings changes

With `internal_config: true`, as in the default configuration, every change to users, roles, role mappings, action
groups or the audit configuration is a `COMPLIANCE_INTERNAL_CONFIG_WRITE` event, one per changed type, with the type in
`audit_trace_doc_id` and `.opendistro_security` as the index, as OpenSearch records it. The default
`write_metadata_only: true` records who changed what; set it to `false` to see the whole new configuration (or only the
change, with `write_log_diffs: true`). Password hashes always show as `__HASH__`.

`CLUSTER_SETTINGS_CHANGED` and `INDEX_SETTINGS_CHANGED` record each `PUT _cluster/settings` and `PUT {index}/_settings`.
They are off by default; take them out of `disabled_categories` to record them:

```json
{
  "audit_category": "CLUSTER_SETTINGS_CHANGED",
  "audit_request_layer": "TRANSPORT",
  "audit_request_effective_user": "admin",
  "audit_transport_action": "cluster:admin/settings/update",
  "audit_settings_changes": [
    {"setting": "cluster.routing.allocation.enable", "old_value": null, "new_value": "primaries",
     "scope": "persistent", "operation": "set"}
  ]
}
```

A setting whose name holds `password`, `secret` or `token` shows its values as `***REDACTED***`.

### What a node started with

With `external_config: true` under `compliance`, each node records its settings and environment once per start as
`COMPLIANCE_EXTERNAL_CONFIG` (10.0.0), so an auditor sees which node ran with what. `audit_request_body` holds:

```json
{
  "external_configuration": {
    "opensearch_yml": {"cluster": {"name": "site-1"}, "security": {"compliance": {"salt": "***REDACTED***"}}},
    "os_environment": {"LANG": "C", "OPENSEARCH_INITIAL_ADMIN_PASSWORD": "***REDACTED***"},
    "java_properties": {},
    "sha256_checksum": "4be1…"
  }
}
```

OpenSearch writes passwords into this event as they are. Edgewit hides values that may be secrets: by name (`pass`,
`secret`, `token`, `key`, `salt`, `credential`, `webhook`, `authorization`), and URLs with a login and private keys under any
name. A secret under a name that says nothing (`FOO=changeme`) is shown, so look at one event before you ship the log
elsewhere.

## Not recorded yet

- In a cluster, a watched document's write (`COMPLIANCE_DOC_WRITE`) when its primary shard is on another node than the
  one that got the request.
