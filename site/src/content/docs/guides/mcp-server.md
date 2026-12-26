---
title: MCP server
description: Let Claude, an editor or any other assistant search your indices over the Model Context Protocol, with the rights of a user of yours.
---

Assistants learn to use other programs over the Model Context Protocol, MCP. Edgewit speaks it since 23.5.0, with OpenSearch's API: the
[tools of agents](../agents/#the-tools) become tools of the assistant. "Look into our repair log, which pump broke most often?" then works in the
window where you already write.

No model is needed in Edgewit for this. The assistant has one.

## Turn it on

Nothing is served until you say so, twice. First the server:

```sh
curl -X PUT localhost:9200/_cluster/settings -H 'Content-Type: application/json' -d '{
  "persistent": { "plugins.ml_commons.mcp_server_enabled": true }
}'
```

Then each tool:

```sh
curl -X POST localhost:9200/_plugins/_ml/mcp/tools/_register -H 'Content-Type: application/json' -d '{
  "tools": [
    { "name": "list_indices", "type": "ListIndexTool" },
    { "name": "show_fields", "type": "IndexMappingTool" },
    { "name": "search", "type": "SearchIndexTool" }
  ]
}'
```

With these three an assistant finds its way through all that its user may read. To give it one door only, fix the rest:

```json
{ "tools": [ {
  "name": "search_repairs", "type": "SearchIndexTool",
  "description": "Finds repairs of pumps. Fields: pump (number), day (date), text (what was done).",
  "parameters": { "input": "{ \"index\": \"repairs\", \"query\": { \"size\": 5, \"query\": { \"match\": { \"text\": \"${parameters.what}\" } } } }" },
  "attributes": { "input_schema": {
    "type": "object", "properties": { "what": { "type": "string", "description": "Words to look for" } }, "required": [ "what" ]
  } }
} ] }
```

`description` and `input_schema` are all that the assistant knows about a tool. A sentence about the fields saves it two calls.

| | |
|---|---|
| `GET /_plugins/_ml/mcp/tools/_list` | What is served |
| `POST …/tools/_update` | Changes `description`, `parameters` or `attributes` of the tools with these names |
| `POST …/tools/_remove` with `["search"]` | Serves them no longer |

## Connect an assistant

The address is `https://<your node>:9200/_plugins/_ml/mcp`, the transport is "streamable HTTP", and the sign-in is a header like for every other
request. In Claude Code:

```sh
claude mcp add --transport http edgewit https://localhost:9200/_plugins/_ml/mcp --header "Authorization: ApiKey $EDGEWIT_KEY"
```

Many other programs take a file like this:

```json
{ "mcpServers": { "edgewit": {
  "type": "http", "url": "https://localhost:9200/_plugins/_ml/mcp",
  "headers": { "Authorization": "ApiKey <your key>" }
} } }
```

In a program of your own, with the official Python package:

```python
from mcp import Client

async with Client("http://localhost:9200/_plugins/_ml/mcp") as edgewit:
    found = await edgewit.call_tool("search_repairs", {"what": "seal"})
```

## Who may do what

An assistant has the rights of the [user](../users-and-roles/) it signs in as, in every tool: indices, documents and fields that a role hides
stay hidden. Make a user for it that may read what it needs, and nothing else.

| To | A role needs |
|---|---|
| use the server | `cluster:admin/opensearch/ml/mcp/server`, and to read the indices |
| say what is served | `cluster:admin/opensearch/ml/mcp_tools/*` |

:::caution
Without [security](../users-and-roles/), whoever reaches the port can use the tools, as they can already use every other request. And what a
tool finds goes to the company behind the assistant.
:::

## Compared with OpenSearch

The requests are the same. Each message is a `POST` with one answer; there are no sessions, and no streams. The server names Edgewit, and
promises only what it does. The differences are in the [compatibility table](../../reference/compatibility/).
