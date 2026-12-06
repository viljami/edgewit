# 0005. Index catalog: durable metadata, create-body model, index resolver

Status: accepted (T-40 split). Spec §3 D2, §4 (v0.6: create body subset, multi-target paths, durable metadata), §6 `data_dir`.

## Decision

- **Where it lives.** Index metadata, the create-body parser, the mapping model and the index resolver live in
  `edgewit-core` (no HTTP), because index definition files (M7) reuse the same JSON. `edgewit` only routes, checks
  query parameters and renders.
- **One catalog file.** All index metadata is one file, `<data_dir>/catalog.json` (serde, internal format). Every
  change (create, delete, mapping update, multi-target delete or mapping update) rewrites it atomically: write
  `catalog.json.tmp`, fsync it, rename over `catalog.json`, fsync `data_dir`. Only then is the request acknowledged.
  A crash leaves either the old or the new file, so there is never a partly created index. `catalog.json.tmp` left
  by a crash is ignored (and overwritten) at startup.
- **Startup.** `Catalog::open(data_dir)` creates `data_dir` if missing, loads `catalog.json` if present, and proves
  `data_dir` is a writable directory (it writes the catalog back atomically). Any failure is an error naming the path;
  `main` prints it and exits 1. Loading happens before the listener binds.
- **Concurrency.** `Catalog` holds its state behind one `std::sync::Mutex`; a change holds the lock through the
  fsync, so changes are serialized. Handlers call catalog methods in `tokio::task::spawn_blocking`. The router gets
  the catalog as axum state: `edgewit::app(catalog: Arc<Catalog>) -> Router`.
- **Metadata per index:** name, uuid (16 random bytes, URL-safe base64 without padding: 22 chars), creation_date
  (epoch ms), settings (`number_of_replicas` 0 or 1, optional `refresh_interval` string) and a typed `Mappings`
  (`dynamic`: strict | false; `properties`: field name to a field type, `object` holding its own properties, `date`
  holding an optional `format`). `number_of_shards` is always 1 and `version.created` is the constant `137317927`
  (OpenSearch 3.10.1), so neither is stored.
- **Rendering** to OpenSearch's GET shape (string settings, `dynamic` as a string, no `"type":"object"`, date
  `format` only when it is not the default) is a function of the model, in core, used by every GET-like route.
- **Errors.** Core returns `IndexError { kind, reason, index }`; `kind` names the OpenSearch error type
  (`index_not_found_exception`, `resource_already_exists_exception`, `invalid_index_name_exception`,
  `mapper_parsing_exception`, `settings_exception`, `parse_exception`, `illegal_argument_exception`). `edgewit` maps
  it to `OpenSearchError` (ADR 0002): 404 for `index_not_found_exception`, 400 otherwise, plus `error.index` when set.
- **Resolver.** `Catalog::resolve(expr)` turns `{index}` into existing names, sorted, without duplicates: split on
  `,`; `_all` and `*` match every index; a part with `*` is a glob that may match nothing; any other part must exist,
  else `index_not_found_exception` for the first missing name and nothing is changed. GET, HEAD, DELETE, `_mapping`
  and `_cat/indices` use it; search (M5) will too.

## Rejected

- One metadata file per index: creating or deleting several indices is no longer one atomic step, and startup must
  clean half-written directories.
- A metadata WAL: the catalog is small and changes rarely; an atomic file replace gives the same D2 promise with less
  code.
- Storing mappings as raw `serde_json::Value`: M3 needs typed fields for the tantivy schema, and validation would run
  twice.
- An async lock (`tokio::sync::Mutex`): fsync is blocking anyway; `spawn_blocking` keeps it off the runtime threads.
