# 0509: What each clause did

- Date: 2027-01-02
- Extends: [ADR 0045](0045-validate-and-explain.md)

## Context

An explanation added up to the right score but did not say where it came from: a constant clause in a `bool` was called `Const`, a `filter` was not shown, a `nested` query was one line, and a `bool` that did not match named itself instead
of the clause that failed.

## Decision

- **A clause says its name when it is compiled.** A query compiled for an explanation (`Context::explained`) wraps each clause without parts in one that knows its query as Lucene shows it. An ordinary search compiles as before.
- **Filters are listed from the compiled `bool`,** after Edgewit has rewritten it as Lucene does, so a filter that was asked for twice, or that a `must` clause asks for too, stands there once.
- **A `nested` query picks the object that decides,** the worst for `score_mode: min` and the best for the others, and explains that one in the index of objects it was found in.
- **Why a document does not match is asked of the request's clauses,** one by one, since a compiled query answers only for documents it finds.

## Differences that stay

- Lucene numbers objects and documents together; Edgewit's range of objects starts at 0 for each document, and the document's number is its own.
- In an index with `nested` fields OpenSearch adds a filter on `_primary_term`, or on `_nested_path`, to find documents and not their objects. Edgewit does not need those and does not show them.
- Lucene drops a clause that every document of a segment matches, and then shows what is left. Edgewit knows that only of `match_all`.
- A clause that Lucene takes out of a `bool` inside another keeps its place among the scoring clauses; Edgewit shows filters last.

## Consequences

- An explanation of a `nested` query scores the document's objects twice.
- Tests that compare the text of an explanation in full see more lines than before.
