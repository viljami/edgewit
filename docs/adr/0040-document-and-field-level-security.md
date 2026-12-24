# 0040. Document- and field-level security

Status: accepted. Spec §6.

## Context

Until 3.1, a role with `dls`, `fls` or `masked_fields` was refused at load and in the REST API (ADR 0032), so a
deployment that needs "each team sees its own documents" or "nobody but HR sees `salary`" could not use Edgewit's
roles for it. OpenSearch's security plugin applies them to every read of a restricted index:
<https://docs.opensearch.org/latest/security/access-control/document-level-security/> and
<https://docs.opensearch.org/latest/security/access-control/field-level-security/>.

## Decision

- **What a role states.** `dls` is a query, as JSON text, with OpenSearch's user variables (`${user.name}`,
  `${user_name}`, `${user.roles}`, `${attr.internal.<name>}`); each value is filled in escaped as the inside of a JSON
  string, so a user name with a quote cannot change the query's shape, and a variable without a value makes the query
  match nothing. `fls` lists fields to show (`title`) or, with `~`, fields to hide (`~ssn`), with `*` wildcards; one
  grant may not mix the two, and a pattern names a field and everything under it (`title` also names
  `title.keyword`). At load and in the API a `dls` that is not a JSON object is refused; a query that does not parse is
  refused when a search runs it (400). `masked_fields` was refused until 3.45.0 (see "Field masking" below).
- **Which grants count.** Every grant whose index patterns match the index or one of its aliases, whatever its actions.
  The `dls` queries are joined with OR, and a field is shown when any `fls` rule shows it. A grant without `dls` or
  `fls` does not lift another's restriction: OpenSearch's default, `plugins.security.dfm_empty_overrides_all: false`.
- **Documents.** The joined query is one more per-index filter of the search, beside an alias filter, so hits, totals,
  aggregations, `top_hits`, scroll pages and counts see only the documents it matches. It reads the fields that `fls`
  hides too, for a role may leave documents out by a field that its users are not to see. Until 9.0.0 it did not, so a
  `must_not` on a hidden field left nothing out.
- **Fields.** A hidden field leaves the index's mappings for that search: a query, `exists`, sort, aggregation,
  `fields` or `docvalue_fields` on it finds an unmapped field, and `query_string` or `multi_match` over `*` does not
  reach it. It also leaves `_source` (hits, `top_hits`, highlights, gets), and `_field_caps` does not list it. The rule
  travels with the index's metadata in the search's targets (never stored), so every hit the search renders applies it.
- **Gets.** `GET /{index}/_doc/{id}` and `_mget` check the document against the query with a search of that one id, so
  a document the user may not read is `found: false`, and one that has to match a query is found once it is refreshed,
  as a search finds it.
- **Refused rather than answered in full**, with a 403 `security_exception` naming the request, for a user whose roles
  restrict the index: `_update` and `_bulk` updates (OpenSearch's own refusal, "Update is not supported when FLS or DLS
  or Fieldmasking is activated"), `_delete_by_query`, `_update_by_query`, creating or searching a point in time (these
  three until ADR 0243, which also changes how a get reads its document), and every other `indices:data/read/*` action that does not apply restrictions; for a user with any restriction,
  `_reindex` (until ADR 0243). A search of a restricted rollup index is a 400.

## In a cluster (3.45.0)

OpenSearch carries the user in the thread context of every transport request, and each node evaluates the user's
`dls`, `fls` and `masked_fields` for its own shards. Edgewit does the same:

- **What travels:** the user (name, backend roles, attributes, directly given roles) and the roles mapped to it on the
  coordinating node, never the compiled restrictions. Each node rebuilds the privileges from its own security files,
  which are the same on every node (`security.source = "files"`). Only a restricted user's identity is sent; other
  requests are unchanged.
- **Where:** a shard search (`_search`, `_msearch`, `_count`, `_cat/count`) goes to `/_cluster_internal/search_as`
  instead of `/_cluster_internal/search`, a forwarded get or other request to `/_cluster_internal/forward_as/...`, with
  the identity in a header. Each `_mget` part runs as the caller, on this node or another. The coordinating node
  restricts the index metadata it reduces with, so aggregations and hidden fields come out as on a single node.
- **Fails closed:** a node that does not know these paths (older than 3.45.0) answers 404, and a node whose security
  is not loaded, or that cannot read the identity, answers with an error: the request fails rather than run without
  the restrictions. The identity header is dropped from any request on the plain forward path, so only the path that
  expects it honors it.
- **Trust:** the transport is mutual TLS between the cluster's nodes, so only a node can send an identity, as only a
  node can send OpenSearch's thread context.

## Field masking (3.45.0)

OpenSearch's `masked_fields` (<https://docs.opensearch.org/latest/security/access-control/field-masking/>) shows a
field's values, hashed or rewritten, instead of hiding them.

- **Entries**, as in the plugin: `field` (hashed with the default), `field::ALGORITHM` (a Java message digest name:
  `MD5`, `SHA-1`, `SHA-224`, `SHA-256`, `SHA-384`, `SHA-512`, `SHA-512/224`, `SHA-512/256`, `SHA3-224`, `SHA3-256`,
  `SHA3-384`, `SHA3-512`) and `field::/regex/::replacement`, with any number of regex and replacement pairs applied in
  turn. Field names take `*` wildcards, and `name.keyword` is masked as `name`. An entry that does not parse is refused
  at load and in the API with the plugin's message ("Invalid algorithm X", "A regular expression needs to be wrapped in
  /.../").
- **The default hash** is the plugin's: `BLAKE2b` with a 32-byte digest, salted with the first 16 bytes of
  `security.compliance.salt` (`plugins.security.compliance.salt`, OpenSearch's public default when unset), as lowercase
  hex, so a hash is the same on Edgewit and OpenSearch with the same salt. `security.masked_fields.algorithm`
  (`plugins.security.masked_fields.algorithm.default`) picks another digest, or `BLAKE2B_LEGACY_DEFAULT`. A salt
  shorter than 16 bytes or an unknown algorithm stops startup. `BLAKE2b` is implemented in `edgewit-security` (RFC
  7693, a few dozen lines) because the `blake2` crate is not in the tree; the other digests come from the RustCrypto
  crates the tree already has.
- **Several roles:** every matching grant's entries count, and for each field the first entry that names it decides.
  A grant without masks does not lift another's (`dfm_empty_overrides_all: false`), as for `dls` and `fls`.
- **Where values are masked:** string values in `_source`, wherever a hit or a document is shown (searches,
  `_msearch`, scrolls, `top_hits`, `fields`, highlights, gets and `_mget`), after `fls`. Numbers, booleans and dates
  stay as they are, as in OpenSearch. Where the mapping has a value and a document an object, which
  `index.mapping.ignore_conflicts` takes (ADR 0163), every string in the object is masked. The masks travel with the index's metadata in the search's targets, beside the
  `fls` rule.
- **What still reads the real values**, as in OpenSearch: queries. A term query on a masked field's real value matches,
  so a user can test a guess; give masked fields to users who may know the values exist, and hide with `fls` what
  they may not probe.
- **Refused rather than answered with real values** (403 `security_exception`, **documented divergence:** OpenSearch
  masks a field's doc values too, so it answers them masked): aggregations, sorts, `collapse` and suggesters on a
  masked field, and scripts (`script_fields`, `runtime_mappings`, script sorts and aggregation scripts) for a user with
  masks on the index, because they read the indexed values, which Edgewit does not mask. SQL and PPL queries that
  group or sort on a masked field are refused the same way. A sort counts wherever hits show it, in `top_hits` and `inner_hits` too.
- **`explain` is refused for a user with masks on the index** as well: it names the words that a query found, so
  `{"fuzzy": {"ssn": "123-45-6780"}}` would tell the real value next to a guess.
- **Suggestions are refused where documents are hidden** (ADR 0164): `suggest` reads the words of all documents.

## Consequences

- Edgewit can now hold data for several teams in one index and show each only its part, with the roles written for
  OpenSearch working unchanged.
- Restrictions in `_reindex`, `_delete_by_query` and point in time searches came with ADR 0243. Field masking and restrictions in a cluster came in 3.45.0.
- Writes stay open, as in OpenSearch: a user with write permissions can index documents its query hides. OpenSearch's
  `plugins.security.dls.write_blocked` is not offered.
- Rollup jobs and snapshots read whole indices as the system, as they did before; creating them needs permissions a
  restricted reader does not get from the read action groups.
