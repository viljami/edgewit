# 0445: a comma between indices in SQL reads both

- Date: 2026-12-28
- Changes: [ADR 0331](0331-sql-joins-and-subqueries-in-from.md)

## Context

ADR 0331 read `FROM a, b` as a join without a condition, as SQL says: every document of `a` beside every one of `b`. OpenSearch 3.10.1 reads the documents of both, one after the
other, as `_search` does with `/a,b`. `SELECT count(*) FROM logs-1, logs-2` was a product here and is a sum there. ADR 0331 had looked at names such as `a.t`, for which
OpenSearch answers `NULL`s.

## Decision

- **Indices with commas between them are one index expression** when none has an alias, no `JOIN` follows and no name in the statement begins with one of them and a dot.
- **Otherwise they are joined**, as before: `FROM a x, b y WHERE x.id = y.id`, or `SELECT a.id FROM a, b`. OpenSearch gives `NULL`s for these, which helps nobody.
- **It ships with the major version of [ADR 0444](0444-settings-that-limit-requests.md)**, because the answer of a statement that worked changes.
