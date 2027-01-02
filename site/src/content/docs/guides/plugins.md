---
title: Plugins
description: Extend Edgewit with sidecar plugins, separate processes that own a /_plugins path, and where WebAssembly would fit later.
---

OpenSearch's plugins are Java jars that run inside its JVM, so none of them can run in Edgewit. Edgewit grows through
**sidecar plugins** instead: a separate process, usually another container next to Edgewit, that owns a path under
`/_plugins`. Edgewit signs the caller in, checks their permission and forwards the request. The sidecar can be written
in any language, can crash or restart without touching Edgewit, and a device that does not need it never runs it.

The design and its reasons are in [ADR 0051](https://github.com/viljami/edgewit/blob/main/docs/adr/0051-sidecar-plugins.md).

## Add a sidecar

List each sidecar as `<name>=http://<host>:<port>` in `plugins.sidecars`:

```toml
[plugins]
sidecars = ["_reporting=http://reports:9300"]
timeout_secs = 60
```

or, comma-separated, in the environment:

```yaml
services:
  edgewit:
    image: ghcr.io/viljami/edgewit:latest
    environment:
      EDGEWIT_PLUGINS__SIDECARS: _reporting=http://reports:9300
  reports:
    image: example/reports-sidecar:latest   # your sidecar
```

Every request to `/_plugins/_reporting` or a path under it now goes to the sidecar. Other paths, including other
`/_plugins/...` paths, stay with Edgewit.

A name is `_` followed by lowercase letters, digits, `_` or `-`. The names of the APIs that Edgewit serves itself are taken, and Edgewit does not start with a
sidecar that has one of them: `_alerting`, `_anomaly_detection`, `_asynchronous_search`, `_directquery`, `_flow_framework`, `_forecast`, `_ism`, `_knn`, `_ltr`, `_ml`, `_neural`, `_notifications`, `_observability`, `_ppl`, `_query`, `_refresh_search_analyzers`, `_replication`, `_rollup`, `_search_relevance`, `_security`, `_security_analytics`, `_sm`, `_sql`, `_transform`. The [compatibility page](../../reference/compatibility/) says what each of them
does. Before 36.0.0, 13 of them could be used and [hid Edgewit's own API](../../project/upgrading-to-36/). The URL is plain HTTP with a host and an optional port: run the sidecar
on the same machine or a private container network. HTTPS to a sidecar is not supported yet.

## Permissions

With security on (the default), a caller needs a cluster permission for each sidecar:

| Request | Permission |
| --- | --- |
| `GET` or `HEAD` | `cluster:admin/edgewit/plugins/<name>/read` |
| Any other method | `cluster:admin/edgewit/plugins/<name>/write` |

`all_access` grants both for every sidecar. To let a role read from one sidecar only:

```yaml
report_reader:
  cluster_permissions:
    - "cluster:admin/edgewit/plugins/_reporting/read"
```

A caller without the permission gets OpenSearch's 403 `security_exception`, and the sidecar never sees the request.

## What a sidecar receives

The request as the caller sent it: method, path, query, headers and body, streamed. Edgewit changes only this:

- `Authorization` and `Cookie` are removed, so a sidecar never sees a user's password.
- `X-Edgewit-User` holds the signed-in user's name and `X-Edgewit-Roles` their roles, comma-separated. A caller
  cannot set these: Edgewit removes them from the request first. With security off, neither is sent. A sidecar
  authorizes against them, so a caller whose name or a role name cannot be carried in a header faithfully — a
  control character, or the `,` that separates roles in a role name — is refused with a `403` rather than forwarded
  without a true identity.
- Hop-by-hop headers (`Connection`, `Transfer-Encoding`, ...) are removed.

The sidecar's answer goes back to the caller as it is: status, headers and a streamed body. Write errors in
OpenSearch's error shape, so clients read them like any other.

If the sidecar needs data from Edgewit, it calls Edgewit's REST API with **its own** internal user, whose roles
limit what it can read and write. When it acts for a user, it is trusted to apply that user's limits, so grant
`cluster:admin/edgewit/plugins/<name>/*` only to roles that may see what the sidecar can see.

## When a sidecar fails

| Situation | Answer |
| --- | --- |
| The sidecar cannot be reached | 502 `plugin_unavailable_exception`, "sidecar plugin [_reporting] is unavailable"; the cause is logged |
| No answer started within `plugins.timeout_secs` | 504 `timeout_exception` |

OpenSearch has neither answer, since its plugins run inside the node.

## Not yet

- HTTPS between Edgewit and a sidecar.
- Sidecars listed in `_cat/plugins` and `_nodes`.
- `filter_path` on a sidecar's answer.
- In a cluster, each node forwards to the sidecars in its own configuration.

## Sidecars and WebAssembly

Sidecars suit whole features that run once per request or on a schedule. They do not suit work that runs once per
document, token or bucket, because each call is a local HTTP round trip. That kind of extension (custom ingest
processors, scoring scripts, tokenizers) would use an embedded WebAssembly runtime later. Its modules would load at
runtime too, but the runtime itself is compiled into Edgewit, so it would be a build option.

| | Sidecar | WebAssembly module (later) |
| --- | --- | --- |
| Runs | In its own process | Inside Edgewit, sandboxed |
| Called | Once per request to `/_plugins/<name>` | Per document, token or bucket |
| Good for | Reports, custom models, bridges to other systems | Ingest processors, scripts, analyzers |
| Language | Any | Any that compiles to WebAssembly |
| Cost in Edgewit | A forwarding layer, already in every image | A runtime of about 2 MB or more, as a build option |
