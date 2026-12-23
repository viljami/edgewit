# 0182. Field aliases

Status: accepted. Spec §4 (mappings).

## Context

Dashboards and queries written for one set of field names (`source.ip`) meet indices with another (`client_addr`). OpenSearch's
`alias` field gives a field a second name, and Edgewit refused the type.

## Decision

- **`FieldType::Alias` holds the path of its target**, and nothing in the index: no column, no terms. An alias added to an index
  finds the documents that are already there, and one pointed elsewhere needs no reindex.
- **A search is renamed once per index, before it compiles.** `search::aliased` replaces the aliases in queries and aggregations by
  their targets. Everything behind it reads columns and terms by the names it always had. `fields::lookup` follows an alias, so that
  what only asks for a type needs nothing more.
- **Patterns expand to the aliases too** (`fields: ["*"]`, `highlight`, `_field_caps`). A pattern that names a field and its alias has
  the field once, with its boost twice, as in OpenSearch.
- **Answers use the name that was asked for** in `fields`, `docvalue_fields`, `highlight` and `collapse`. Errors, `_validate` and
  `_explain` name the target, as in OpenSearch. `_source` never has an alias.
- **Security:** an alias of a field that a role hides or masks is not in the mappings that role sees. A masked field is refused by its
  name in sorts and aggregations, and an alias would have been a way around. The role's own `dls` query still
  reads such an alias: a role may leave documents out by it (ADR 0040).

## Checked

Every answer of the compat tests comes from OpenSearch 3.10.1: ten mappings it refuses, six updates, ten documents, 34 queries, 16
searches and 13 aggregations.

## Consequences

- An index without an alias is searched as before: one walk over its mappings finds that there is none.
- **Documented divergences:**
  - A document with a new field that a dynamic template maps as an `alias` is a 400 with another reason.
  - `unmapped_type: alias` in a sort is a 400 (`No mapper found for type [alias]`).
  - With `index.mapping.ignore_conflicts`, an Edgewit setting, a value for an alias is left out of the document.
- SQL and PPL read an alias as its target, and `SELECT *` has a column for it. The SQL plugin's answer was not compared.
