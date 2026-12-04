# 0001. HTTP stack and crate layout

Status: accepted (T-001 split), amended in T-002 (serving loop). Human direction: axum; axum-test in-process tests.

## Decision

- **axum 0.8 router, served by a small hyper-util accept loop** (`edgewit::serve`, `src/serve.rs`) on one
  `tokio::net::TcpListener`. Each connection goes through hyper-util's auto connection builder
  (`server::conn::auto::Builder` with `TokioExecutor`): HTTP/1.1 with keep-alive and h2c (prior knowledge) on the same
  port. The loop is what `axum::serve` does, plus one line: `http1().timer(TokioTimer::new())`. `axum::serve` gives
  hyper no timer, so hyper's 30 s HTTP/1 header-read timeout never runs and a client that never finishes its headers
  holds a connection forever (T-002 red-team F1). A failed `accept` (for example, out of file descriptors) backs off
  100 ms and retries. hyper's default HTTP/2 `max_concurrent_streams` (200) covers spec §5 and AC5. Wiring
  `limits.max_concurrent_streams` and other limits to the builder is deferred until it is tested.
- **hyper-util is a direct dependency** (`server-auto`, `service`, `tokio`). It was already in the tree through axum, so
  it adds no new crate.
- **`crates/edgewit` is a library plus a thin binary.** `src/lib.rs` exposes `pub fn app() -> axum::Router` and
  `pub async fn serve(TcpListener, Router)`, so integration tests in `crates/edgewit/tests/` (axum-test) build the same
  router as the binary. `src/main.rs` only parses config, sets up logging, binds and calls `serve`.
- **The reported OpenSearch version is a constant** in the server crate (`OPENSEARCH_VERSION = "3.10.1"`). The compat
  test against the oracle keeps it equal to `ci.yml`. No build script: build metadata (`build_hash`, `build_date`)
  comes from `option_env!` with fixed non-empty fallbacks.

## Rejected

- `axum::serve`: no hyper timer, so no header-read timeout (F1), and axum 0.8 offers no hook to add one.
- `axum::serve` plus a tower timeout layer: runs only after headers are parsed, so it cannot catch a half-sent request.
- hyper directly, without hyper-util: we would rewrite the HTTP/1.1 + h2c version sniffing that hyper-util's auto
  builder already does.
- Binary-only crate: integration tests could not reach the router in-process.
- A `build.rs` that generates the version or build data: more moving parts than a constant plus a compat test.
