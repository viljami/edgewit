# 0369: Refusals of 24.0

- Date: 2026-12-27

## Context

Edgewit took ISM policies and a sort that OpenSearch 3.10.1 refuses. A client developed against Edgewit then fails against
OpenSearch. They were collected for the next major release, which the stored fields (ADR 0367) make necessary.

## Decision

- **ISM policies:** `states`, `actions` and `transitions` are lists, and `conditions` an object; `null` and a single value are
  a 400. A size or a number of documents of zero is a 400, as a condition that is always met.
- **`_shard_doc`** in a `sort` needs a point in time, and may be named once. In a scroll it is a 400 too.
- **Policies already saved are not checked again.**

## Consequences

- A breaking change: 24.0.
- Rollup jobs are still read more loosely than in OpenSearch. They get a milestone of their own.
