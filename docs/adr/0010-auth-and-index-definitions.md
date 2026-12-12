# 0010. Token auth and index definition files

Status: accepted (M7). Spec §6 auth and index definition files, Q8, Q9.

## Decision

- **One token, two ways to send it.** `edgewit::auth::Guard` holds the token and `auth.basic_username`. A request
  passes with `Authorization: Bearer <token>`, or with HTTP Basic whose user is `basic_username` and whose password
  is the token (Q8: most OpenSearch clients offer only Basic). Schemes are case-insensitive. The token is compared
  with `subtle::ConstantTimeEq`, which takes the same time for any token of the same length; only the length can
  show. The user name is not secret and is compared normally, but the token check runs whatever it is.
- **Where the token comes from.** `auth.token_file` or `EDGEWIT_AUTH_TOKEN`, never the config file (spec §6), and
  not both: that is a startup error, as is auth enabled without a token or with an empty one. Whitespace around the
  token is dropped, so a file written with `echo` works. With auth disabled a token is ignored. No error message,
  log line or `Debug` output contains the token.
- **What is guarded.** `auth::protect` wraps the whole router in one middleware, fallbacks included, so an unknown
  path or method without a token is a 401, not a 404 or 405 that reveals the routes. `GET /` and
  `GET /_cluster/health` stay open for load balancers and health checks; `HEAD /` does not, as the spec names only
  `GET`. The `/_edgewit/` endpoints are guarded like the rest (spec §5).
- **The 401.** OpenSearch's security plugin answers a missing or wrong credential with `401`, a plain-text body
  `Unauthorized` and `WWW-Authenticate: Basic realm="..."`. Edgewit sends the same body and two challenges,
  `Basic realm="Edgewit"` and `Bearer realm="Edgewit"`. The oracle runs without the security plugin, so this is
  checked by Edgewit's own e2e tests, not by snapshots.
- **Exposure warning.** With auth disabled and `bind` not a loopback address, startup logs a warning (spec §6).
  The image binds `0.0.0.0`, so a default container warns.
- **Index definition files.** `edgewit-core::definitions` reads every `*.json` in `index_definitions_dir`, sorted,
  skipping other files. The file name without `.json` is the index name and is validated like `PUT /{index}`; the
  body is parsed by `CreateBody::parse`, so a file is refused exactly when `PUT /{index}` would refuse it. `apply`
  runs before the bind, so the server never answers with a half-applied set:
  - a missing index is created with the file's settings and mappings;
  - an existing index gets the file's mappings merged with the `PUT /{index}/_mapping` rules (`Mappings::merge`):
    new fields are added, `dynamic` is set to the file's, a changed type or date format is a startup error naming
    the file and the field. Nothing is committed when nothing changed;
  - settings apply only at creation. Changed settings in the file are logged as a warning and not applied, since
    `PUT /{index}/_settings` does not exist yet.
  Each index is its own catalog commit, so a later file's error leaves earlier ones applied; the next start, with the
  file fixed, finds them unchanged.
- **Defined indices cannot be deleted (Q9).** `Catalog::protect` records the defined names in memory after `apply`.
  `Catalog::delete` and `delete_resolved` check them under the catalog lock and refuse with 400
  `illegal_argument_exception`, `index [name] is defined by a file in index_definitions_dir and cannot be deleted`;
  a wildcard that matches a defined index deletes nothing. Removing the file and restarting makes the index
  deletable again; it is not deleted by the restart.

## Consequences

- One shared token, no users or roles. Per-user auth would be a plugin (spec §10 extension points).
- The token's length is not hidden. Hashing both sides first would hide it, but adds a crate for little gain.
- A definition file cannot remove a field or change a type; that needs a new index, as in OpenSearch.
