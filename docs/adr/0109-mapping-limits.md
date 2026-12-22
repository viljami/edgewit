# 0109. OpenSearch's limits on mappings and documents

Status: accepted. Spec §4 (index settings, mappings). Extends ADR 0038 (`dynamic: true` by default).

## Context

With `dynamic: true`, the default, one document with 5,000 new keys added 5,000 fields to an index, and a client that
puts values into keys adds fields forever. Every field costs memory on the node, a place in the catalog and time in each
mapping change, and nothing removes one. OpenSearch calls this a mapping explosion and limits it.

## Decision

- **Five index settings, with OpenSearch's names, defaults and ranges:** `index.mapping.total_fields.limit` (1000),
  `index.mapping.depth.limit` (20, at most 1000), `index.mapping.nested_fields.limit` (50),
  `index.mapping.nested_objects.limit` (10000) and `index.mapping.field_name_length.limit` (50000, also its highest
  value). They can be given at creation or in a template, changed on an open index and reset with `null`.
- **Mappings are checked whenever they are given or change:** index creation, `PUT _mapping`, index and component
  templates, index definition files, and dynamic mapping, in OpenSearch's order: total fields, depth, field name, nested
  fields. Objects and multi-fields count as fields. A document whose new fields pass a limit is refused and maps
  nothing; in a `_bulk` only that item fails.
- **A document is checked as it is read:** its objects and its arrays may each nest as deep as the depth limit, and its
  `nested` fields may hold as many objects as `nested_objects.limit`, over the whole document.
- **What exists stays usable.** Limits are never checked against mappings that are already there, only when they
  change. An index from an older release that is larger than a limit opens, searches and takes documents without new
  fields. An object that such an index already maps deeper than the limit still takes values, which OpenSearch would
  refuse, since otherwise an upgrade would stop its writes.
- **Copies are not refused.** An index restored from a snapshot, or a follower of another cluster's index, gets limits
  raised to what its mappings need, shown in its settings. A follower takes every document its leader took.

## Consequences

- One document can no longer fill a node's memory with fields. A client that needs more raises the limit per index.
- After an upgrade, an index with more than 1000 fields refuses new ones, and a stored template with mappings over a
  limit refuses to make an index, until the limit is raised in its settings. No stored data changes, and catalogs from
  older releases read as before.
- **Documented divergences:** known objects deeper than the limit, as above. When several objects or names are over a
  limit, OpenSearch names one in the order of a hash map; Edgewit names the first object it meets, or the longest name.
  Changing a component template does not check the index templates made of it again; the index they make is checked.
  The snapshot restore and follower rules are Edgewit's. `total_fields.ignore_dynamic_beyond_limit` is not supported and
  is refused as an unknown setting.
- A snapshot that holds a document with more than 10,000 `nested` objects is restored with a higher
  `index.mapping.nested_objects.limit` in the request's `index_settings`.
