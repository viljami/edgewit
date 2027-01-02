# 0516: The last five security requests of the specification

- Date: 2027-01-02
- Changes: [ADR 0364](0364-sign-in-configuration-and-forgetting-sign-ins.md), [ADR 0420](0420-only-some-requests-are-answered.md) and [ADR 0474](0474-the-nodes-that-may-join.md), which left them out

## Context

OpenSearch's API specification lists `GET`, `POST` and `PUT /_plugins/_security/api/cache`, `POST …/api/migrate` and `GET …/api/validate`. The security plugin answered them until 2.19. OpenSearch 3.10.1 does not: the first three are a 405, the others "no handler found".
They were left out for that reason, and were the last requests of the security API that counted as missing.

None of them ever did anything for a cluster of OpenSearch 1 or later. The cache can only be emptied, and the other two are about configuration of Open Distro for Elasticsearch 6.

## Decision

- **Edgewit answers them as OpenSearch 2.19.0 does,** the last version that has them. An old tool that asks gets the answer it knows, instead of an error that looks like a wrong address.
- `GET`, `POST` and `PUT api/cache` are a 501, "Method GET not supported for this action."
- `api/migrate` and `api/validate` are a 400, "Can not migrate configuration because it was already migrated." That is true of every configuration here: Edgewit never had the old form.
- `accept_invalid` is read and checked, and changes nothing. Another method is a 405 that names the right ones.
- Who has no access to the REST API gets the 403 of the others.
- The compatibility page says that these requests do nothing, and that 3.10.1 has dropped them.

## Consequences

Edgewit differs from 3.10.1 here on purpose: a 501 or a 400 with a reason, where 3.10.1 has a 405 or a 400 without a handler. No client can use either.
