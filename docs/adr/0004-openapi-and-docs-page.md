# 0004. OpenAPI document and docs page

Status: accepted (T-001 split). Spec §5 (Edgewit-only endpoints), §10 (v2 review). Human direction: generated from
the axum routes, assets bundled.

## Decision

- **utoipa + utoipa-axum.** Routes are registered through `utoipa_axum::router::OpenApiRouter` with `#[utoipa::path]`
  on each handler, so the document is built at compile time from the same definitions that route requests.
  `/_edgewit/openapi.json` and `/_edgewit/docs` are listed in the document too (AC25). `HEAD /` is listed explicitly.
- **Docs page: utoipa-swagger-ui with the `vendored` feature** (assets from the `utoipa-swagger-ui-vendored` crate on
  crates.io). Without `vendored`, its build script downloads Swagger UI from GitHub: no network at build time, and
  crates.io sources only (deny). The page must answer 200 on `/_edgewit/docs` itself, not only on a redirect target
  (AC26).

## Rejected

- aide: its bundled UIs (Scalar, Redoc, Swagger) load assets from a CDN, which fails the offline check (AC26).
- utoipa-scalar, utoipa-redoc, utoipa-rapidoc: same CDN problem.
- A hand-written OpenAPI file: drifts from the routes; spec §5 requires it to be generated.
