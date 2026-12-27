# 0421: Dashboards settings change over the REST API

- Date: 2026-12-27
- Changes: [ADR 0091](0091-dashboards-tenants.md)

## Context

OpenSearch Dashboards has a page on which an administrator turns multitenancy and private tenants on and off and chooses the default
tenant. It saves with `PUT /_plugins/_security/api/tenancy/config`. Edgewit refused that with a 400, because the settings come from
`security.dashboards.*`, so the page could only show them.

## Decision

- **`PUT api/tenancy/config` changes `default_tenant`, `private_tenant_enabled`, `multitenancy_enabled`, `sign_in_options` and
  `preferred_tenants`**, with the checks and texts of OpenSearch 3.10.1. A body leaves what it does not name as it is.
- **Only what was changed is stored**, in `_security/tenancy.json`, the same on every node (ADR 0099). Everything else still follows
  `security.dashboards.*`, so a device whose settings nobody changed over the API behaves as before, and a new value in the
  configuration counts until somebody changes that setting over the API.
- **A change applies to the next request**, on every node.
- With `security.source = "files"` it is a 403, as every other change of the security configuration.
- `sign_in_options` and `preferred_tenants` are for Dashboards alone: it reads them from `dashboardsinfo`.

## Differences that stay

- `index` and `server_username` cannot be changed over the API, as in OpenSearch.
- A boolean may be a text in letters of any case; OpenSearch fails with a 500 for `"False"`. An item of `sign_in_options` that is no text
  is a 400 and not a 500.

## Consequences

- An older cluster manager does not take a change; the answer is a 500 that says so. Older nodes keep their own settings until they are upgraded.
