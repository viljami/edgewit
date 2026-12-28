# 0453: Similar searches count together

- Date: 2026-12-28
- Changes: [ADR 0412](0412-the-top-searches.md), [ADR 0413](0413-searches-are-tasks.md)

## Context

`GET /_insights/top_queries` listed single searches. An application that sends one search a thousand times with other words filled the
list with it, and a search that takes 40 ms a thousand times never showed up. The list showed everybody's searches to whoever could
read it, and Edgewit's own dashboards counted beside those of people. OpenSearch has settings for each of these; Edgewit refused them.

## Decision

- **`search.insights.top_queries.grouping.group_by: similarity` counts similar searches as one.** Two searches are similar when they
  have the same shape: the same queries, aggregations and sort orders, on the same fields of the same types, whatever the values. The
  shape is the text that OpenSearch writes, a tree of names, and `query_group_hashcode` is its MurmurHash3 as in OpenSearch. So a
  group has the same name on both, which 100 kinds of searches showed.
- **Each metric has its own groups.** `measurements` has the sum, `count` the number of searches, and the groups are compared by their
  average. The source, the user and the time are those of the first search.
- **At most `top_n_size` and `grouping.max_groups_excluding_topn` (100) groups are counted in a window.** A search of another group is
  left out then. `grouping.attributes.field_name` and `field_type` take the fields or their types out of the shape.
- **`excluded_indices` leaves out the searches of these indices,** with `*` for any letters, also when a search reads other indices too.
- **`filter_by_mode`** is `none`, `username` or `backend_roles`. A user then sees the searches of their own name, or of users with one of
  their backend roles, in `top_queries` and in `live_queries`. The role `all_access` sees all. Without security nobody has a name, and
  the lists are empty.
- **The settings `search.insights.recommendations.*` are taken,** and change nothing, as in OpenSearch 3.10.1: it has no rule that
  recommends something, and `?recommendations=true` answers empty lists on both.

A shape is made when a search ends, and only with grouping on.

## Differences that stay

- `excluded_indices: ["a["]` is a name like any other. OpenSearch reads it as a regular expression, takes the setting and then loses
  its cluster manager.
- OpenSearch loses searches with `span_within` and `span_containing` while it groups: their shape is an error in its log. Edgewit
  counts them, and so it does the aggregations `children` and `parent`.
- `"sort": {"n": "desc", "k": "asc"}` counts as sorted by `k` and `n`, the order of the names. A list keeps its order.
- A group whose metrics began with other searches shows for each metric the searches of that metric. OpenSearch keeps one record for
  all three and mixes them.
- OpenSearch notices an excluded index only when the search succeeded; Edgewit also when it failed.
- A user with `filter_by_mode` sees a group if its first search is one that they may see. That holds for both.
- `FieldTypeCacheStats` in `health_stats` stays 0: the types come from the mapping in memory.

## Consequences

- Group names stay the same when a cluster moves from OpenSearch to Edgewit, or when a field gets a new analyzer. They change when a
  field gets another type.
