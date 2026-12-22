# 0091. Dashboards tenants

Status: accepted. Spec §6 (Security). Milestone 6 of the security plan of ADR 0076. Builds on ADR 0032 (users and
roles).

## Context

OpenSearch Dashboards keeps saved objects (visualizations, dashboards, index patterns) in tenants: the shared global
tenant, a private tenant per user, and named tenants that roles share
(<https://docs.opensearch.org/latest/security/multi-tenancy/tenant-index/>). The security plugin defines them in
`tenants.yml`, manages them with `/_plugins/_security/api/tenants`, grants them with a role's `tenant_permissions`, and
tells Dashboards which a user may use through `authinfo` and `api/account`. Edgewit kept `tenant_permissions` without
effect, so Dashboards showed every user only the global tenant.

## Decision

Two steps, each usable alone.

### Step 1: tenants and their permissions (vNEXT)

- **`tenants.yml`** (`_meta: {type: tenants, config_version: 2}`) with the plugin's fields: `reserved`, `hidden`,
  `static`, `description`. The plugin's `static_tenants.yml` is built in unchanged, so `global_tenant` always exists,
  is static and cannot be defined, changed or deleted.
- **`/_plugins/_security/api/tenants[/{name}]`** with GET, PUT, PATCH and DELETE, through the same code as the other
  configuration types (ADR 0032): the same messages, `restapi:admin/tenants` for callers outside
  `security.restapi_roles_enabled`, and `description` the only key a body may set (with `hidden` and `reserved` for
  admins), as the plugin's `TenantsApiAction` allows.
- **Tenant permissions**, as the plugin's `TenantPrivileges` evaluates them: a `tenant_permissions` entry gives its
  `tenant_patterns` (with `${user.name}` and the other user variables) write access when its `allowed_actions` expand
  to `kibana:saved_objects/*/write` (`kibana_all_write`), and read access otherwise. Only tenants that `tenants.yml`
  defines count. The plugin's legacy rule is kept: `kibana_user` reads and writes the global tenant unless a grant
  gives it read access there.
- **`authinfo` and `api/account`** show `tenants` as the plugin does (each readable tenant, `true` when writable, and
  the user's own name for its private tenant, `true`) and `user_requested_tenant`, the `securitytenant` header (or
  `security_tenant`) as sent.

### Step 2: saved objects per tenant (next)

Requests to the Dashboards index (`.kibana`) with a `securitytenant` header go to the tenant's own index,
`.kibana_<hash>_<name>` as the plugin names it, after the tenant permission is checked, with
`multitenancy_enabled`, `private_tenant_enabled` and `default_tenant` from `_plugins/_security/api/tenancy/config` and
`dashboardsinfo`.

## Consequences

- Roles written for OpenSearch Dashboards keep their meaning, and Dashboards' tenant selector lists the tenants a user
  may use.
- Until step 2, choosing a tenant does not yet separate saved objects: every tenant reads and writes `.kibana`.
