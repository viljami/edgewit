---
title: Forwarding to OpenSearch
description: Send an Edgewit index on to a central OpenSearch, every create, update and delete, with a rule that survives restarts, outages and failovers.
---

A forwarding rule (6.1.0) copies an index to an OpenSearch cluster as it changes. Edgewit reads the index's
[change feed](../change-feed/) once a second, sends each create, update and delete with `_bulk`, and stores how far it
got. When the target is away, the rule waits and goes on from there.

## Name the target

A target lives in the node's configuration. A rule can only name one, so whoever writes rules never sees its password
and cannot send your documents to an address of their own.

```toml
[forward.targets.central]
url = "https://opensearch.example.com:9200"
username = "edge"
password_file = "/run/secrets/central"
ca_file = "/etc/edgewit/central-ca.pem"
```

As environment variables, with the target's name in capitals:

```sh
EDGEWIT_FORWARD__TARGETS__CENTRAL__URL=https://opensearch.example.com:9200
EDGEWIT_FORWARD__TARGETS__CENTRAL__USERNAME=edge
EDGEWIT_FORWARD__TARGETS__CENTRAL__PASSWORD=…
```

| Key | Meaning |
|---|---|
| `url` | `http://<host>:<port>` or `https://<host>:<port>`. Redirects are not followed |
| `username` | The user at the target; set together with a password |
| `password` | Its password. Give it in the variable, not in the file |
| `password_file` | A file with the password, outside `data_dir`. It is read for every request, so you can change the password while Edgewit runs |
| `ca_file` | PEM certificates that sign the target's certificate. Without it, the system's authorities do |

In a cluster, give every node that can be the cluster manager the same targets.

At the target, the user needs to write to the indices, and to create them if they do not exist. Give it nothing more:
a rule can write to every index this user can.

```yaml
edge_writer:
  cluster_permissions: ["indices:data/write/bulk"]
  index_permissions:
    - index_patterns: ["site7-*"]
      allowed_actions: ["write", "create_index"]
```

## Write a rule

```sh
curl -X PUT localhost:9200/_edgewit/_forward/logs-up -H 'Content-Type: application/json' -d '{
  "index": "logs-*",
  "target": "central",
  "target_index": "site7-{index}"
}'
```

| Field | Default | Meaning |
|---|---|---|
| `index` | required | One index, or one pattern. An index created later joins when it matches |
| `target` | required | The target's name |
| `target_index` | `{index}` | The index to write at the target. `{index}` stands for the source's name; with a pattern it must be there |
| `batch_size` | `1000` | Operations in one `_bulk`, 1 to 10,000. A batch is also cut at 10 MiB |
| `on_error` | `stop` | What to do with a document the target refuses: `stop` or `skip` |

The rule first sends what the index holds, then what changes. Mappings, settings and templates stay behind: put an
index template at the target first, or let OpenSearch map the fields itself. A [data stream](../ingestion/#data-streams)
arrives as its backing indices, each a plain index.

## See how it is doing

```sh
curl 'localhost:9200/_edgewit/_forward/logs-up?pretty'
```

```json
{
  "name": "logs-up",
  "index": "logs-*",
  "target": "central",
  "target_index": "site7-{index}",
  "batch_size": 1000,
  "on_error": "stop",
  "status": "stopped",
  "lag": 12,
  "indices": [
    {
      "index": "logs-1",
      "target_index": "site7-logs-1",
      "status": "stopped",
      "lag": 12,
      "sent": 48210,
      "skipped": 0,
      "error": {
        "type": "mapper_parsing_exception",
        "reason": "failed to parse field [n] of type [long] in document with id 'a'. …",
        "_id": "a"
      }
    }
  ]
}
```

`lag` is how many operations the target is behind, at most: a document written twice counts twice. A rule has the worst status of its indices:

| `status` | Meaning | What to do |
|---|---|---|
| `running` | Up to date, or catching up | Nothing |
| `paused` | You paused it | `_resume` it |
| `retrying` | The target cannot be reached, is overloaded or refuses the user. Edgewit tries again, after 1 second at first and after at most 60 | Look at `error` if it stays |
| `stopped` | The target refused a document, or the feed expired. The other indices of the rule go on | Fix the cause, then `_resume` |

| Request | Does |
|---|---|
| `GET /_edgewit/_forward` | Lists every rule |
| `POST /_edgewit/_forward/<name>/_pause` | Holds a rule where it is |
| `POST /_edgewit/_forward/<name>/_resume` | Goes on, also after an error |
| `DELETE /_edgewit/_forward/<name>` | Removes the rule; the target keeps its documents |

## What arrives

**The same documents, under the same ids.** Each one carries a version that grows with every write, so OpenSearch keeps
the newest, even when a batch is sent twice. That version is what `_version` shows at the target.

**The latest state.** A document written three times between two reads is sent once.

**Deletes, but not expiry.** Deleting a document deletes it at the target. Deleting an index does not, and neither does
`index.data.retention`: an edge node can keep a week while the center keeps years.

**Restarts and failovers lose nothing.** Edgewit stores its position after the target has confirmed a batch. In a
cluster the elected cluster manager forwards, and the next one goes on from the same position.

## When a rule stops

- **A document the target cannot take**, such as a word in a field mapped as a number. Fix the mapping or the document
  and resume, or replace the rule with `"on_error": "skip"`: refused documents are then left out and counted in
  `skipped`.
- **`version_conflict_engine_exception`**: the target has a newer version of the document. Either something else
  writes there, or you deleted the index in Edgewit and created it again under the same name. Delete the index at the
  target, or forward to another name.
- **`changes_expired_exception`**: the target was away during more than 10,000 deletes on one shard, and some of them
  are forgotten. `_resume` sends the whole index again; documents deleted in the meantime can remain at the target.

## Permissions

With security on, a user needs these to write a rule:

- `cluster:admin/edgewit/forward/put`, and `get`, `delete`, `pause` and `resume` for the other requests
- `indices:data/read/changes` on the indices, which the `read` action group holds, without document- or field-level
  restrictions

The rule keeps reading as the user who wrote it. Take the permission away, and it stops sending.

The reasons behind the design are in
[ADR 0129](https://github.com/viljami/edgewit/blob/main/docs/adr/0129-forwarding-to-opensearch.md).
