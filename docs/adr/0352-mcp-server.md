# 0352. The MCP server

Status: accepted. Spec §4.

## Context

Assistants such as Claude and editors with a model inside use other programs over the Model Context Protocol (MCP). OpenSearch's ML Commons has an MCP server that lends them the tools of agents (ADR 0351): `_plugins/_ml/mcp`, and `…/mcp/tools` to say which.

The protocol's specification of 2025-11-25 was read, and the same messages went to OpenSearch 3.10.1 and to Edgewit.

## Decision

- **OpenSearch's API and its transport,** "streamable HTTP" without sessions: each message is a `POST` with one answer in JSON. Nothing is kept between messages, so every node can answer every one. `GET` is a 405, as the protocol wants it from a server that never begins to talk.
- **`edgewit_agents::mcp` reads and writes the messages** without IO. No library for the protocol: a server without sessions needs six kinds of messages.
- **Nobody is served by default.** `plugins.ml_commons.mcp_server_enabled` is off, as in OpenSearch, and no tool is served until somebody registers it. The tools are kept with the agents.
- **A program has the rights of the user it signs in as.** It needs `cluster:admin/opensearch/ml/mcp/server`, and what the tools do is checked as in an agent. To change what is served, a role needs `cluster:admin/opensearch/ml/mcp_tools/{register,update,remove,list}`.

## Verification

- Compatibility tests recorded from OpenSearch 3.10.1, and server tests, also over a restart.
- The official Python client of the protocol lists and uses the tools.

## Documented divergences

- **Who answers:** the server says it is Edgewit, and names only what it does: no `logging`, and no notice when tools change.
- **A method that there is not** has the code -32601 of JSON-RPC. OpenSearch says -32603.
- **A tool that is not served** is named in the message. OpenSearch says `invalid_tool_name`.
- **`initialize` without `params`** is -32602. OpenSearch answers with an error of Java.
- **The `parameters` of a served tool** are used in every call. OpenSearch gives them to the tool only when it is made, so `index` of a `SearchIndexTool` is asked for all the same.
- **A change of the tools** is answered by one node, for all.

## Consequences

- Whoever runs the program at the other end gets what the tools find.
- Tools that ask a model or another service can be served too. They cost money with every use.
