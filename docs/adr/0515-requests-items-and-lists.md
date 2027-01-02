# ADR 0515: requests switched off, bulk items in the audit log, and revoked certificates

- Status: accepted
- Date: 2027-01-02

## Context

Three settings of OpenSearch's security plugin were missing: `plugins.security.restapi.endpoints_disabled.*`, which takes single requests of the security REST API from a role; `resolve_bulk_requests` of the audit log, which Edgewit kept and did not
act on; and `plugins.security.ssl.http.crl.*`, the revocation lists of client certificates.

## Decision

- **`security.restapi_endpoints_disabled.<role>.<ENDPOINT>`** is a list of methods, with `*` for all. A user's roles that have a list are compared: a request is switched off when each of these lists has it. `global` holds for everybody. So a role
  without a list beside one with a list lifts nothing, as in OpenSearch. `permissionsinfo` shows the result as `disabled_endpoints`, and every method of every endpoint to a user without a role for the API.
- **The `restapi:admin/…` permission of an endpoint** helps against the list of a role, and not against `global`.
- **`ACCOUNT` is shown and not enforced**, as in OpenSearch: users can always change their own password.
- **`resolve_bulk_requests: true`** records an event for each operation of a `_bulk`, granted or refused, with its request (`IndexRequest`, `UpdateRequest`, `DeleteRequest`), its `audit_trace_doc_id` and `audit_trace_shard_id`, and its own
  document in place of the body of the whole request. Without it, a refused shard is one event (`BulkShardRequest`), where Edgewit had one for each refused operation.
- **`tls.client_crl_file`** holds the lists, PEM or DER. A certificate that is listed, or whose authority has no list that is still valid, ends the handshake. The file is looked at with each certificate and read again when it changed, because
  a list is replaced every few days and a restart for that would stop the service. If it cannot be read, no certificate counts until it can. `tls.client_crl_whole_chain` looks up the authorities between too.

## Documented divergences

- An endpoint or a method that there is not, and a role that may not use the API at all, stop the start. OpenSearch logs the first two and ignores all three, so a typo leaves the request open.
- An operation without an `_id` is recorded without an id and a shard: both are chosen later. So is one on an index that the `_bulk` makes without its shard.
- A single `PUT /{index}/_doc/{id}` is one event. With `resolve_bulk_requests` OpenSearch records it again as an item of a `_bulk`.
- Edgewit asks no OCSP server and fetches no list from the address in a certificate. OpenSearch does both unless `disable_ocsp` and `disable_crldp` are set. A list in the file decides alone, as with these two set.
- A certificate is checked when the connection opens. OpenSearch checks it with each request, so an open connection ends there when its certificate is taken back.
- `plugins.security.ssl.http.crl.validation_date`, which pretends another date, is not there.

## Consequences

- No new dependency: rustls checks the lists.
- Nobody's configuration changes its meaning: all three are off unless they are set. The one change without a setting is the number of `MISSING_PRIVILEGES` events of a `_bulk` with several refused operations on one shard.
