# 0002. Structured errors and query parameters

Status: accepted (T-001 split). Spec §1 (documented divergence), §5 (error shape).

## Decision

- **One error type**, `error::OpenSearchError { status, kind, reason }`, implements `IntoResponse` and renders
  `{"error": {"root_cause": [{"type", "reason"}], "type", "reason"}, "status"}` with `application/json`. Every error
  path, including the router fallbacks, returns it.
- **Unknown route:** `Router::fallback` gives 400 `illegal_argument_exception`,
  `no handler found for uri [<path?query>] and method [<METHOD>]`.
- **Wrong method:** `Router::method_not_allowed_fallback` gives 405 `method_not_allowed_exception`,
  `Incorrect HTTP method for uri [<path>] and method [<METHOD>], allowed: [<sorted methods>]`, with an `Allow` header.
- **Query parameters are allow-listed per route** in one `params` module. Every route accepts `pretty`. Any other
  parameter not on the route's list gives OpenSearch's 400
  `request [<path>] contains unrecognized parameter: [<name>]`. Invalid values (for example `wait_for_status=purple`)
  give 400 `illegal_argument_exception`.
- **`?pretty`** is handled where JSON is rendered (one helper), not per handler.

## Rejected

- Plain-string errors where OpenSearch uses them: the human chose structured errors everywhere (spec §1).
- Ignoring unknown parameters (axum's default): it silently differs from OpenSearch.
- A middleware that rewrites axum's default 404/405 responses: it reconstructs information the router already has.
