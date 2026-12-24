# 0244. Documents without a value in a `composite`

Status: accepted. Spec §5. Changes ADR 0035 and ADR 0239.

## Context

A source of a `composite` with `missing_bucket: true` groups the documents without a value under `null`. Edgewit took the parameter and left
the documents out, so a client that adds up the buckets got too few. SQL's `GROUP BY` worked around it with a search for each combination of
missing fields.

## Decision

- **A key for no value.** The source's `terms`, `histogram` or `date_histogram` gives such a document the key `Nothing`, as the `missing`
  parameter gives it a value. The chain of ADR 0035 stays as it is, also for a field that the index does not have.
- **Between nodes** `Nothing` is a new last variant of the keys. A node of an older version cannot read it: during a rolling upgrade a search
  with `missing_bucket` over nodes of both versions fails for those shards.
- **Order:** `null` is below all values, and `missing_order` (`first`, `last`) puts it at one end whatever `order` says. `after` takes `null`.
- **SQL and PPL** group with `missing_bucket`: one search for a statement, whatever the number of fields.

## Consequences

- `missing_order` without `missing_bucket`, and `null` in `after` of a source without it, are a 400, as in OpenSearch. So is an `after` with more or fewer
  values than there are sources. The shards refuse them, which the error says.
- A `composite` still orders the addresses of an `ip` field as text: `10.0.0.1` comes before `9.0.0.1`. OpenSearch orders them as numbers, and so does Edgewit since ADR 0242.
