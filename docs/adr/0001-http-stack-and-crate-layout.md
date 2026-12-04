# 0001. HTTP stack and crate layout

Status: accepted (T-001 split). Human direction: axum; axum-test in-process tests.

## Decision

- **axum 0.8 served by `axum::serve`** on one `tokio::net::TcpListener`. With axum features `http1` and `http2`,
  `axum::serve` uses hyper-util's auto connection builder: HTTP/1.1 with keep-alive and h2c (prior knowledge) on the
  same port, with no extra code. hyper's default HTTP/2 `max_concurrent_streams` (200) covers spec §5 and AC5.
  Wiring `limits.max_concurrent_streams` to h2 is deferred until it is tested.
- **`crates/edgewit` is a library plus a thin binary.** `src/lib.rs` exposes `pub fn app() -> axum::Router`, so
  integration tests in `crates/edgewit/tests/` (axum-test) build the same router as the binary. `src/main.rs` only
  parses config, sets up logging, binds and serves.
- **The reported OpenSearch version is a constant** in the server crate (`OPENSEARCH_VERSION = "3.10.1"`). The compat
  test against the oracle keeps it equal to `ci.yml`. No build script: build metadata (`build_hash`, `build_date`)
  comes from `option_env!` with fixed non-empty fallbacks.

## Rejected

- hyper directly: more code for the same HTTP/1.1 + h2c behavior.
- Binary-only crate: integration tests could not reach the router in-process.
- A `build.rs` that generates the version or build data: more moving parts than a constant plus a compat test.
