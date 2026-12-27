# 0395: Requests in the other forms that OpenSearch takes

- Date: 2026-12-27
- Changes: [ADR 0014](0014-aliases.md), [ADR 0016](0016-ism.md)

## Context

The API parity on the web site counts the requests of OpenSearch's specification that Edgewit answers. Some of the missing
ones are other forms of requests that Edgewit has: an alias put by `PUT /_alias` or `PUT /{index}/_aliases/{name}`,
`_setting` for `_settings`, `_flush/synced`, ISM's requests without a name, and `_open` and `_close` without an index.
ISM's `explain` also takes a `POST` with a filter.

## Decision

- **An alias put alone has one reader** (`edgewit-core::alias::put`) for all its paths. As in OpenSearch, `index` and `alias` in the
  body win over the path, the last value of a list counts, `null` is passed over, and a name may be written
  `index_routing`, `indexRouting` or `index-routing`.
- **The security layer asks the same reader** which index and alias a request means, and checks `indices:admin/aliases` on
  those. A check of the path alone would let a body name an index that the user may not touch. The audit log shows these names.
- **`_flush/synced` is a flush that answers with counts.** Edgewit has no sync markers to write. 3.10.1 has none either.
- **A filtered `explain` keeps what OpenSearch keeps.** An index under another policy than `policy_id` is shown as one without
  a policy. One in another `state`, or with another `action_type` or `failed`, is left out. Indices without a policy stay.
- **The requests without a name are refused with OpenSearch's words**: "Missing indices", "index is missing".

## Differences that stay

- `index` and `name` are not taken as query parameters (`PUT /_alias?index=a&name=b`, `POST /_plugins/_ism/add?index=a`). They
  are refused, never ignored.
- A filtered `explain` with a body of spaces is refused as one without a body, not for a wrong token.
- `POST /{index}/_upgrade` is left out: it is deprecated, and Edgewit has no segments of older Lucene versions.

## Consequences

- 85 alias requests and 48 filters were recorded from OpenSearch 3.10.1. Edgewit's unit tests and the compatibility tests read
  the same lists.
