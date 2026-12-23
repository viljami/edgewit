# 0163. An index may leave out the fields that conflict with its mapping

Status: accepted. Spec §4 (index settings). Builds on ADR 0162 (`ignore_malformed` and `_ignored`).

## Context

`ignore_malformed` does not help when a value comes where the mapping has an object, or the other way round: OpenSearch
refuses the document. Two services that log `user` as a name and as an object cannot share an index. Users have asked for
this since 2015 (elastic/elasticsearch issue 12366); opensearch-project/OpenSearch issue 23745 proposes a setting. No OpenSearch
release has one.

## Decision

- **The setting is `index.mapping.ignore_conflicts`,** as the issue proposes: `false` unless given, and changed only while the
  index is closed. OpenSearch 3.10.1 refuses it, so no client written for it sends it.
- **A conflict leaves out the whole field:** all its values in that document, and everything under it. An index that
  took the values that fit would find a document by half a list, and the half would depend on the order of the writes.
- **`fields::Conflicts` finds the paths in one walk** over the document, only in an index with the setting. The document
  check, the values that are indexed and the objects of `nested` queries skip what it covers.
- **`_ignored` names each path,** objects included, and `_source` stays as it was sent.
- **`ignore_malformed` goes first** for a field that has it: a list keeps the values that fit.
- **Everything else is still refused:** malformed JSON, metadata names, mapping limits, `dynamic: strict`, and a value that only a
  multi-field refuses.

## Consequences

- Nothing changes for an index without the setting, and nothing on disk.
- Upgrade every node of a cluster before using it.
- An index with the setting cannot be restored to OpenSearch with its settings; its documents can be reindexed there, where the
  conflicting ones are refused.
- The issue proposes a `Warning` header too. Edgewit sends none: `_ignored` says it for good.
- If OpenSearch ships the feature with another name or meaning, Edgewit follows it.
