---
title: Search templates
description: Keep a query on the server under a name, and let applications send only the values. How to write, test, store and run mustache templates in Edgewit.
---

A search template is a search with holes. The application names the template and sends the values, so a query can change
without a new release of every application that uses it. Since 13.2.0, templates written for OpenSearch work in Edgewit as they are.

## Store one and use it

```sh
curl -X PUT 'localhost:9200/_scripts/errors-of' -H 'Content-Type: application/json' -d '{
  "script": {
    "lang": "mustache",
    "source": {
      "query": { "bool": { "filter": [
        { "term": { "service": "{{service}}" } },
        { "range": { "@timestamp": { "gte": "now-{{hours}}{{^hours}}1{{/hours}}h" } } }
      ] } },
      "size": 20
    }
  }
}'

curl 'localhost:9200/logs/_search/template' -H 'Content-Type: application/json' -d '{
  "id": "errors-of",
  "params": { "service": "checkout" }
}'
```

The answer is that of `_search`, with a `status`. Without `hours`, the search goes back one hour: `{{^hours}}1{{/hours}}`
writes `1` when the value is missing.

`GET` and `DELETE /_scripts/{id}` show and delete a template. To run one that is not stored, send its `source` in place of `id`.

## See what a template writes

`_render/template` shows the search and does not run it:

```sh
curl 'localhost:9200/_render/template/errors-of' -H 'Content-Type: application/json' -d '{
  "params": { "service": "checkout", "hours": 6 }
}'
```

```json
{"template_output":{"query":{"bool":{"filter":[{"term":{"service":"checkout"}},{"range":{"@timestamp":{"gte":"now-6h"}}}]}},"size":20}}
```

## What a template can hold

| | Writes |
|---|---|
| `{{name}}` | The value, with quotes and line ends escaped as in a JSON string. `{{user.name}}` and `{{list.0}}` reach inside |
| `{{{name}}}`, `{{&name}}` | The value as it is |
| `{{#name}}…{{/name}}` | What is inside, once for each entry of a list, or once if there is a value; `{{.}}` is the entry |
| `{{^name}}…{{/name}}` | What is inside, if there is no value, or it is `false`, `""` or `[]` |
| `{{#toJson}}name{{/toJson}}` | The value as JSON: a list, an object |
| `{{#join}}name{{/join}}` | The entries of a list with commas between; `{{#join delimiter='; '}}name{{/join delimiter='; '}}` with something else |
| `{{#url}}…{{/url}}` | What is inside, encoded for a URL |
| `{{! note }}` | Nothing |

Numbers, lists and conditions often stand where JSON allows no text. Give such a `source` as a string:

```json
{
  "source": "{ \"query\": { \"terms\": { \"service\": {{#toJson}}services{{/toJson}} } }, \"size\": {{size}} }",
  "params": { "services": ["checkout", "search"], "size": 5 }
}
```

A `source` that is an object must be JSON before it is filled in. Its numbers can be `"{{size}}"`, because a search reads
`"size": "5"` like `"size": 5`.

## Several at once

`_msearch/template` takes a line with the index and a line with the template for each search. A template that fails has its error
at its place in `responses`; the others run.

```sh
curl 'localhost:9200/_msearch/template' -H 'Content-Type: application/x-ndjson' --data-binary '{"index": "logs"}
{"id": "errors-of", "params": {"service": "checkout"}}
{"index": "logs"}
{"id": "errors-of", "params": {"service": "search", "hours": 24}}
'
```

## Who may do what

| Action | Permission |
|---|---|
| `_search/template` | `indices:data/read/search/template` and `indices:data/read/search` on the index |
| `_msearch/template` | `indices:data/read/msearch/template` on the cluster, then as `_msearch` |
| `_render/template` | `indices:data/read/search/template/render` on the cluster |
| `_scripts` | `cluster:admin/script/put`, `get` and `delete` on the cluster |
| `_script_language`, `_script_context` | `cluster:admin/script_language/get`, `cluster:admin/script_context/get` on the cluster |

A template does not widen what its user may read: hidden documents and fields stay hidden. It is no fence either. Someone who may
use `_search/template` can send a template of their own.

## Limits

- `_scripts` keeps `mustache` and [`painless`](../scripts/), not `expression`.
- `size`, `from`, `sort` and `q` in the URL have no effect, as in OpenSearch: the template says these.
- A template is at most 65,535 bytes, and writes at most 64 MiB.
- **In a cluster,** upgrade every node before you store a template.
