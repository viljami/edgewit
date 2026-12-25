# 0260. A request body in the URL

Status: accepted. Spec §4.

## Context

A client that cannot send a body with a `GET` sends it as `source`, with `source_content_type`. Edgewit refused both.

## Decision

- A layer turns the parameters into the body (`source_param`), for the APIs that read them in OpenSearch. It runs before the layers that read a body, so a role that may not search an index cannot reach it with an `_msearch` in the URL.
- A request with a body keeps it, and its `source` is an unrecognized parameter, as in OpenSearch.
- A missing or unknown type is a 500, as in OpenSearch.

## Where Edgewit differs

- Every type is read as JSON, as in a body.
- An empty `source` is no body, where OpenSearch answers a 400.
- The mistake in the type is answered before the user is checked.
