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

### Step 1: tenants and their permissions (3.45.0)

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

### Step 2: saved objects per tenant (3.45.0)

As the plugin's `DashboardsMultitenancySystemIndexHandler` (the privilege evaluation of OpenSearch 3) decides it, for
a request that names one index or alias by name, from a user other than the Dashboards server user, while
multitenancy is on:

- **The Dashboards index** (`.kibana`): with no tenant (the global tenant), the request runs on `.kibana` when the
  user may read (`indices:admin/get`, `indices:data/read/{get,search,msearch,mget}`) or otherwise write
  `global_tenant`. With a tenant, it runs on the tenant's alias, `<index>_<Java hashCode of the name>_<name in
  lowercase letters and digits>` (`.kibana_-152937574_admintenant` for `admin_tenant`), once the user may read or
  write that tenant; `__user__` is the user's private tenant, named after the user, which its owner always has
  unless `private_tenant_enabled` is off. The path, and the `_index` of `_bulk` operations and `_mget` documents,
  are rewritten; the security layer now runs before routing so the new path is the one routed.
- **A tenant's index** (a name that starts with `.kibana`): allowed when it is the requested tenant's alias or one of
  its concrete indices; for the global tenant, only a concrete index whose alias is `.kibana`. Any other is refused.
- **The tenant permission stands in for index permissions** on these indices, as in the plugin: no index permission
  is checked once it allows the request. A refusal is the usual 403 for the request's action.
- **A missing tenant index** is created on the first write as the plugin creates it: `<alias>_1`, with the alias, one
  shard and `auto_expand_replicas: 0-1`.
- **Settings**: `security.dashboards.{multitenancy_enabled, private_tenant_enabled, default_tenant, index,
  server_username}`, the plugin's `config.dynamic.kibana` with its defaults (`true`, `true`, `""`, `.kibana`,
  `kibanaserver`). `GET _plugins/_security/dashboardsinfo` shows them as the plugin does, and `GET
  _plugins/_security/api/tenancy/config` to security admins; `PUT` on it is refused (400), since they come from
  Edgewit's configuration.

## Consequences

- Roles written for OpenSearch Dashboards keep their meaning, and Dashboards' tenant selector lists the tenants a user
  may use.
- Each tenant keeps its own saved objects, so teams no longer see or change each other's dashboards.
- As in OpenSearch, a user needs a tenant permission on `global_tenant` to use `.kibana` directly, and even an admin
  reaches another tenant's index only by asking for that tenant. Turn `security.dashboards.multitenancy_enabled` off
  to keep the old behavior.
- Divergence: an index pattern or a list that includes `.kibana` takes the usual index permission checks, where the
  plugin would resolve it first and apply the tenant rules when it resolves to one index.
