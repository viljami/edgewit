# 0003. Configuration and logging

Status: accepted (T-001 split). Spec §6.

## Decision

- **serde + toml with `deny_unknown_fields`**, one `Config` struct (nested `log`, `limits`, `auth`). One pure function,
  `config::load(args, env) -> Result<Config, ConfigError>`, takes the CLI args and environment as iterators, so unit
  tests need no process or file system state beyond a temp file.
- **Layering:** defaults < file < env. The file is parsed to a TOML table. Each `EDGEWIT_*` variable (except
  `EDGEWIT_CONFIG` and `EDGEWIT_AUTH_TOKEN`) maps to a dotted key (`__` means nesting, lower case). A variable whose
  key is not in the spec §6 list is an error that names the variable. The value is parsed as a TOML value, or kept as a
  string if that fails, and then set in the table. The merged table is deserialized once, so the file and the env share
  one validation path.
- **Errors name the dotted key and the rejected value** (spec §6). Semantic checks (`bind` parses as a socket address,
  `writer_memory_mb >= 15`, `log.level` in the allowed set, `data_dir` present) run after deserialization.
- **CLI:** hand-parsed. `--config <path>`, `--version`/`-V` (exits 0 before any config is read, because CI's image job
  runs `edgewit --version` with no data dir). Any other argument is an error.
- **Startup failure:** message on stderr, exit code 1.
- **Logging:** `tracing` + `tracing-subscriber` (fmt), with the level from `log.level` only, to stderr. `RUST_LOG` is
  not read: one source of truth for the level. The builder removes `RUST_LOG` from the Dockerfile.

## Rejected

- figment or config-rs: neither rejects unknown environment variables by name without custom code, so they add a
  dependency and still need the same code.
- clap: two flags do not justify it.
- `RUST_LOG`/`EnvFilter`: a second way to set the level, outside spec §6.
