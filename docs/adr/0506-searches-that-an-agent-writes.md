# 0506: Searches that an agent writes

- Date: 2026-12-30
- Extends: [ADR 0228](0228-search-pipelines.md) and [ADR 0351](0351-agents.md)

## Context

OpenSearch's agentic search takes a question in place of a query: the query `agentic`, the search request processor `agentic_query_translator`, which has an agent of ML Commons write the search, the response processor
`agentic_context`, which shows what the agent did, and the tool `QueryPlanningTool`, in which a model writes the query. Edgewit refused both processors and had no such tool.

## Decision

- **The prompts are OpenSearch's,** word for word, taken from its constants. Models are sensitive to them, and what works with one server should work with the other. They are text files of `edgewit-agents`.
- **The translator is a processor that waits for a model** ([ADR 0341](0341-models-write-the-vectors.md)): the core asks for a `Wish::Query` of the agent, the server runs the agent and the pipeline goes on. The core stays without IO.
- **An agent runs with the rights of the user who searches.** The tool reads the mappings and one document through the node's own API as that user. An index that the agent chooses is checked again before it is searched, since
  the security layer only saw the one in the URL.
- **What the agent wrote is read as a search before it takes the place of the body.** `ext`, `_source` and the pipeline stay from the request.
- **`agentic` without the processor, or inside another query, is refused by the index,** as in OpenSearch, not by the parser.
- **A failed translation ends the search,** also with `ignore_failure`: without it there is nothing to search for. OpenSearch does the same.
- **The two templates of Flow Framework** for agentic search are brought too.

## Differences that stay

- The mappings and the document that a model sees have their fields in alphabetical order.
- A query that an agent writes cannot look something up in another document: `terms` with a lookup, `more_like_this` and `percolate` by id, `indexed_shape`. Edgewit resolves these before the pipeline runs. Such a search is an error.
- A missing index is told without the `index_not_found_exception` below it.
- Agents of the types `conversational_flow` and `plan_execute_and_reflect` write no queries, as in OpenSearch 3.10.1.

## Consequences

Each search costs at least one call of a language model. The compat tests check what is refused before a model is asked. What an agent says and does is checked in Edgewit's own tests, against answers recorded from OpenSearch 3.10.1 with
a stand-in for the model.
