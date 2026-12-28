# 0408: PPL commands on the rows of a search

- Date: 2026-12-27
- Changes: [ADR 0048](0048-ppl.md), [ADR 0050](0050-ppl-eval-dedup-top.md)

## Context

OpenSearch 3.10.1 has 52 PPL commands, Edgewit had 10. Fourteen of the others work on the rows of one search: `table`, `reverse`, `regex`,
`rex`, `parse`, `grok`, `replace`, `fillnull`, `trendline`, `eventstats`, `addtotals`, `addcoltotals`, `flatten` and `transpose`. `fields` and `rename` took no names
with `*`. The plugin answers them with its second engine, Calcite, which has been the default since 3.3.

## Decision

- **The commands run on the rows, after the search.** The leading `where`, `eval`, `rename`, `sort`, `head` and `stats` still go to the
  search. A `where` behind `parse` is computed.
- **Each row keeps its rank** in the order last asked for. `reverse` turns the ranks around, so it works where the sorted field is gone, and rows that
  were equal stay as they were, as in OpenSearch. Without an order it sorts by `@timestamp`, the newest first, or changes nothing.
- **`grok` has the plugin's patterns**, those of Logstash 1.4 under the Apache License 2.0, and not those of the `grok` ingest processor:
  `%{WORD}` without a name gives a field `WORD`, also inside another pattern.
- **Patterns run on Edgewit's own engine for Java's expressions**, which gives up on a pattern that expands for too long, and replacements stop at
  the size that ingest processors allow.
- **`\` in a string escapes only quotes and itself**, in SQL and PPL. `'\d+'` had lost its backslash, so `regexp` with `\d` or `\w` found nothing.
- **The limits are the plugin's defaults**: `rex` lists up to 10 matches, `transpose` shows up to 10,000 rows.
- **`_explain` names each command's operator.** OpenSearch without Calcite refuses these commands, so there is nothing to compare with.

## Differences that stay

- `eventstats … by` keeps the rows in their order. OpenSearch gives them in the order of its hash table.
- In `rex mode=sed` with the flags `g` or `i`, `\1` stands for the group. OpenSearch writes `$1`.
- A wrong expression, a pattern that does not compile, a trend of a text and a `transpose` of an object are a 400 with a reason, where OpenSearch
  answers a 500.
- `grok` takes the first of two references with one name. OpenSearch answers a 500. A name with a type, such as `%{INT:n:int}`, has the value;
  OpenSearch's is empty.
- `sum` of a group without any value, behind one of these commands, is `null`. OpenSearch gives 0 where it can still ask the index and `null`
  where it cannot, as after `head`.
- After `rename o as x`, `x*` also names `x.a`. `flatten` puts its columns last.
- A field that is not there is `Field [x] not found.` for every command. OpenSearch lists the fields for some.
- `earliest`, `latest` and `row_number` of `eventstats` do not parse.

## Consequences

- `rename` of a name that is not there changes nothing, as in OpenSearch. It was a 400.
- The rows of a query without a `head` are those of the search, up to `plugins.query.size_limit`'s default of 10,000.
- The commands that read more than one search (`append`, `join`, `lookup`, `union` and others) are the next milestone.
