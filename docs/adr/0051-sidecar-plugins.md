# 0051. Sidecar plugins, and where WebAssembly would fit

Status: accepted. Spec §5, §6, §10 ("Plugin system"). Builds on ADR 0030 (sidecar ingestion) and ADR 0032 (security).

## Context

OpenSearch grows through plugins: jars loaded into the node's JVM that implement Java interfaces (`ActionPlugin` for
REST routes, `IngestPlugin`, `AnalysisPlugin`, `SearchPlugin`, `MapperPlugin`, `ScriptPlugin`) and call OpenSearch
and Lucene classes directly. Edgewit has no JVM, no Lucene and none of those classes, so no OpenSearch plugin can
run in it, and emulating the Java API would be a second OpenSearch. OpenSearch itself is moving away from in-process
plugins toward out-of-process extensions that talk to the node through an SDK, for the same reasons that matter at
the edge: a plugin's dependencies, its crashes and its memory stay out of the node, and it can be upgraded without a
restart. <https://opensearch.org/blog/technical-roadmap-opensearch-extensibility/>

Edgewit still needs a way to grow without growing the image that runs on a Raspberry Pi. Spec §10 lists a plugin
system as later work; this ADR decides its first mechanism. Two were compared:

- **Sidecars:** a separate process (another container in the same Compose file or pod) that owns a REST path.
  Edgewit stays as it is and forwards requests.
- **WebAssembly modules:** loaded into Edgewit at runtime through an embedded runtime such as Wasmtime, called per
  document, per token or per bucket.

A sidecar needs nothing compiled into Edgewit but a small forwarding layer. WebAssembly needs the runtime compiled in
(about 2 MB for Wasmtime without its compiler, more with Cranelift) and a stable interface for the engine's hot paths.

## Decision

**Sidecars now; WebAssembly later, for what sidecars cannot do well.**

- **`plugins.sidecars`** (spec §6) lists `<name>=http://<host>:<port>`, such as
  `_reporting=http://reports:9300`; `EDGEWIT_PLUGINS__SIDECARS` takes them comma-separated. A name is `_` and then
  lowercase letters, digits, `_` or `-`, as OpenSearch names its plugin paths. The names Edgewit serves itself
  (such as `_security`, `_sql` and, since 36.0.0, `_alerting`; see "Names Edgewit serves itself") are refused, as are a name listed twice, HTTPS, credentials in the
  URL, and a URL with a path or query. A refused entry stops startup with an error that names its position or name,
  never its URL, which could hold a secret put there by mistake.
- **Routing.** Every request to `/_plugins/<name>` or under it, for a listed name, goes to that sidecar: same method,
  path, query, headers and body, streamed both ways. Other paths are untouched, so a path no sidecar owns still gets
  Edgewit's own answer (its 400, 404 or 405). Matching is on the path as written, not percent-decoded, and the
  security layer and the forwarding layer use the same function, so they cannot disagree about who owns a path.
- **Security.** The security layer runs first: the caller signs in as for any request (401 otherwise), and needs the
  cluster permission `cluster:admin/edgewit/plugins/<name>/read` for GET and HEAD, `…/write` for anything else
  (403 `security_exception` otherwise). `all_access` and `cluster_all` grant them; a role can grant one plugin, or
  only reading it, with those names or a pattern such as `cluster:admin/edgewit/plugins/_reporting/*`.
- **What the sidecar sees.** The caller's `Authorization` and `Cookie` headers are dropped, as are hop-by-hop
  headers, so a sidecar never holds a user's password. `X-Edgewit-User` carries the user's name and `X-Edgewit-Roles`
  its roles, comma-separated; both are removed from the caller's request first, so a caller cannot forge them. With
  security off, neither is sent. A sidecar that calls Edgewit back does so with its own internal user, whose roles
  limit what it can do; a sidecar acting for a user is trusted to apply that user's limits, so grant
  `…/plugins/<name>/*` only to roles that may see what the sidecar can see.
- **Failures.** A sidecar that cannot be reached answers 502 `plugin_unavailable_exception`, "sidecar plugin
  [<name>] is unavailable" (the cause is logged at `warn`); one that has not started its answer within
  `plugins.timeout_secs` (default 60) answers 504 `timeout_exception`. Both use OpenSearch's error shape; OpenSearch
  has no such answers, since its plugins run in the node.
- **Not yet:** HTTPS to a sidecar, sidecars in `_cat/plugins` and `_nodes`, `filter_path` on a sidecar's answer, and
  a sidecar shared over a cluster (each node forwards to the sidecars in its own configuration). Each is its own
  milestone when a sidecar needs it.

### Names Edgewit serves itself

A sidecar's paths are looked up before Edgewit's own routes, and are checked with the sidecar's permission. So a sidecar
with the name of a built-in API would hide that API without a word, and would replace its permissions
(`cluster:admin/opendistro/alerting/…`) with `cluster:admin/edgewit/plugins/_alerting/…`. Edgewit therefore refuses to
start with such a name.

The list was written for the first few APIs and not kept up: until 36.0.0 a sidecar could take 13 of them, `_alerting`,
`_knn` and `_notifications` among them. Since 36.0.0 every name under `/_plugins/` in Edgewit's API document is refused,
and a unit test compares the list with that document, so a new API cannot be forgotten. The other side of this is that
an Edgewit version with a new built-in API takes its name away from sidecars, which is a breaking change.

### Sidecars and WebAssembly: distinct roles, small overlap

| | Sidecar | WebAssembly module (later) |
| --- | --- | --- |
| What it is | A separate process with its own REST API | Code Edgewit runs inside its own process |
| Called | Once per request to `/_plugins/<name>` | Per document, per token or per bucket, on the hot path |
| Good for | Whole features: alerting, notifications, anomaly detection, ML, reports, a bridge to another system | Small functions: ingest processors, scoring and update scripts, `bucket_script`, tokenizers and token filters |
| Language | Any; reuses existing libraries and services | Any that compiles to WebAssembly (Rust, Go, C, AssemblyScript) |
| Isolation | Its own process, memory and crashes; restarted alone | A sandbox with fuel and memory limits per call |
| Cost in Edgewit | This forwarding layer; no new crate in the tree | The runtime compiled in, behind a Cargo feature and the C3 image-size gate |
| Cost per call | A local HTTP round trip and serialization | A function call into the sandbox |
| On a Pi | Simply not run | Off unless the edge build turns the feature on |

They overlap only at the edges. A sidecar can serve per-request work that is not on the hot path (a custom endpoint
that runs a search and reshapes the answer). A WebAssembly module could serve a REST endpoint, but would then need a
host API for jobs, storage and outgoing calls that a sidecar gets for free from its own runtime. The rule of thumb:
**if it runs once per request or on a schedule, it is a sidecar; if it runs once per document, token or bucket, it is
WebAssembly**.

### How a WebAssembly runtime would sit beside sidecars

When a task needs per-document extension, it gets its own ADR. The shape this one expects:

- Wasmtime with the Component Model, the interface in WIT (for example `process(doc) -> result<doc, error>` for an
  ingest processor), behind a Cargo feature so the edge build can leave it out.
- Modules uploaded through `_plugins/_wasm` and kept in the catalog, so they load at runtime and are never baked into
  the image.
- Extension points in the order OpenSearch users ask for them: an ingest `wasm` processor, then scripts
  (`"lang": "wasm"` in `script_score`, runtime fields, `_update` and `bucket_script`), then analysis.
- The same permission naming as sidecars, so roles read alike: `cluster:admin/edgewit/plugins/_wasm/…`.

## Consequences

- A feature such as alerting can ship as its own image and run next to Edgewit without growing Edgewit's image or
  memory, and a Pi that does not need it never runs it.
- Edgewit takes no plugin code into its process, so a sidecar cannot crash it, slow its writes or read its data
  directory.
- Edgewit can now answer 502 and 504 under `/_plugins/<name>` for a listed sidecar, which OpenSearch never does.
- Per-document extension (custom ingest processors, scripts, analyzers) still needs either a feature in Edgewit or
  the WebAssembly runtime described above.
- The forwarding client (hyper and hyper-util's client) is already in the tree through `edgewit-cluster`, so the image
  does not grow by a new crate.
