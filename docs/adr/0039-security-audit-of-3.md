# 0039. Security audit of 3.0

Status: accepted. Spec §6.

## Context

Edgewit 3.0 (ADR 0038) turned security on by default and removed the token, so the security layer (ADR 0032) now
guards every node. Scroll and point in time (ADR 0034) arrived after that layer and had not been reviewed with it.
This audit read the 3.0 request path as a signed-in user with few permissions would use it: the open endpoint,
credential parsing and the lockout, the permission each path needs (with percent-encoded paths), the item checks in
bodies, the contexts scroll and point in time keep between requests, the startup checks, and the example sidecar.

## Findings and decisions

- **High: a scroll was readable by any user allowed to scroll.** Scroll ids are a context number, counted up from 1,
  and `/_search/scroll` needs only the cluster permission `indices:data/read/scroll`, which `cluster_composite_ops_ro`
  grants to ordinary readers. Such a user could guess the id of a scroll another user opened on an index they may not
  read, and page through it. Each scroll now keeps the user who opened it; another user's next page is OpenSearch's 403
  `security_exception` "Wrong user in reader context", as its security plugin answers, and freeing another user's
  scroll frees nothing (`num_freed: 0`), also through `DELETE /_search/scroll/_all`, which frees only the caller's
  own scrolls. Without security, scrolls have no owner.
- **Low: anything below `/_plugins/_security/health` answered without credentials.** Only the exact path is open now.
- **Point in time: stricter than OpenSearch, not open.** A `pit` search runs on `/_search`, which needs
  `indices:data/read/search` on every index, so a stolen id gives nothing the user could not already read. OpenSearch
  checks the point in time's own indices instead; that difference is documented as a gap.
- **Reviewed and kept:** the classifier percent-decodes path segments before it checks them, so `%2C` cannot smuggle a
  second index past a pattern; unknown endpoints need every cluster permission; the lockout counts only requests with
  credentials and skips bcrypt for a blocked client; the authentication cache keys on a salted hash of client, user and
  password; the removed-token error names the variable, never its value; the sidecar marks its `Authorization` header
  sensitive.

## Consequences

- Tests: a security test opens a scroll as `admin` on an index the other user cannot read and checks the 403 and the
  refused free; a unit test covers ownership with and without security; the open-endpoint test covers a path below the
  security health. Two end-to-end checks that matched part of a log line now match the whole text.
- A shared scroll id no longer works across users. OpenSearch refuses that too.
