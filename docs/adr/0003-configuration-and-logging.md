# 0003. Configuration and logging

Status: accepted (T-001 split). Spec §6. Amended by T-26: the key's type decides how an env value is parsed; empty
values are rejected.

## Decision

- **serde + toml with `deny_unknown_fields`**, one `Config` struct (nested `log`, `limits`, `auth`). One pure function,
  `config::load(args, env) -> Result<Config, ConfigError>`, takes the CLI args and environment as iterators, so unit
  tests need no process or file system state beyond a temp file.
- **Layering:** defaults < file < env. The file is parsed to a TOML table. Each `EDGEWIT_*` variable (except
  `EDGEWIT_CONFIG` and `EDGEWIT_AUTH_TOKEN`) maps to a dotted key (`__` means nesting, lower case). A variable whose
  key is not in the spec §6 list is an error that names the variable. The key's type decides how the value is read:
  string and path keys (`bind`, `data_dir`, `index_definitions_dir`, `log.level`, `auth.token_file`,
  `auth.basic_username`) take the variable's text verbatim, so `EDGEWIT_AUTH__BASIC_USERNAME=123` is the user `123`;
  numeric and boolean keys (`writer_memory_mb`, `limits.max_body_bytes`, `limits.max_concurrent_streams`,
  `auth.enabled`) parse it as a TOML value, so a wrong type is still a type error naming the variable. The value is
  then set in the table. The merged table is deserialized once, so the file and the env share one validation path.
- **Errors name the dotted key and the rejected value** (spec §6). An `EDGEWIT_*` variable set to the empty string is
  an error naming the variable. Semantic checks (`bind` parses as a socket address, `writer_memory_mb >= 15`,
  `log.level` in the allowed set, `data_dir` present and not empty, so `data_dir = ""` in the file fails like a
  missing `data_dir`) run after deserialization.
- **CLI:** hand-parsed. `--config <path>`, `--version`/`-V` (exits 0 before any config is read, because CI's image job
  runs `edgewit --version` with no data dir). Any other argument is an error.
- **Startup failure:** message on stderr, exit code 1.
- **Logging:** `tracing` + `tracing-subscriber` (fmt), with the level from `log.level` only, to stderr. `RUST_LOG` is
  not read: one source of truth for the level. The builder removes `RUST_LOG` from the Dockerfile.

- **`limits.max_body_bytes`** (added in 2.0.0-alpha.33): `limits::limit_body` wraps the router, outside auth, as
  OpenSearch checks `http.max_content_length` before its security plugin. A `Content-Length` over the limit gets 413
  before the body is read; any other body is wrapped in `http_body_util::Limited`, and passing the limit is a 413 too.
  The 413 has no body, as OpenSearch 3.10.1 answers it (checked with `http.max_content_length=1kb`: 1024 bytes pass,
  1025 do not). axum's own 2 MB `DefaultBodyLimit` is disabled, so the configured limit is the only one. A chunked
  `_bulk` body that passes the limit mid-stream has had its earlier batches written by then (ADR 0007 streams
  batches); OpenSearch buffers the whole body first and writes nothing. Clients that send `Content-Length` see no
  difference.

## Rejected

- figment or config-rs: neither rejects unknown environment variables by name without custom code, so they add a
  dependency and still need the same code.
- clap: two flags do not justify it.
- `RUST_LOG`/`EnvFilter`: a second way to set the level, outside spec §6.
