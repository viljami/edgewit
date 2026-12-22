---
title: Index definition files
description: Declare indices as files, so a device starts with the indices and mappings it needs.
---

On a device you flash and forget, you want the indices to exist before the first document arrives. Index definition
files do that: each `{name}.json` in `index_definitions_dir` holds an OpenSearch
[create index](https://docs.opensearch.org/latest/api-reference/index-apis/create-index/) body, and Edgewit applies
them at startup, before it accepts a request.

## Example

```toml title="edgewit.toml"
data_dir = "/var/lib/edgewit"
index_definitions_dir = "/etc/edgewit/indices"
```

```json title="/etc/edgewit/indices/logs.json"
{
  "settings": { "refresh_interval": "5s" },
  "mappings": {
    "dynamic": "strict",
    "properties": {
      "@timestamp": { "type": "date" },
      "level":      { "type": "keyword" },
      "message":    { "type": "text" }
    }
  }
}
```

The file name is the index name. The body is exactly what `PUT /logs` would take, so you can test a definition with
`curl` first.

## What happens at startup

| The index... | Edgewit... |
|---|---|
| does not exist | creates it and logs `index [logs] created from its definition file` |
| exists, and the file adds fields | adds them and logs `index [logs] mappings updated from its definition file` |
| exists and matches | does nothing |
| exists, and the file changes a field's type | refuses to start: `mapper [level] cannot be changed from type [keyword] to [long]` |
| exists, and the file's `settings` differ | keeps the index's settings and logs a warning; settings apply only when an index is created |

The mapping rules are the same as for `PUT /{index}/_mapping`: fields may be added, never changed. That
includes the [mapping limits](../mappings/#how-large-mappings-may-grow): if the file's new fields pass a limit of the
index, Edgewit refuses to start, so raise the limit with `PUT /{index}/_settings` before you add them to the file.

## Protected from deletion

An index defined by a file cannot be deleted through the API:

```json
{
  "error": {
    "type": "illegal_argument_exception",
    "reason": "index [logs] is defined by a file in index_definitions_dir and cannot be deleted"
  },
  "status": 400
}
```

To retire it, remove the file, restart, then delete the index.
