---
title: Upgrading to 30.0
description: In Edgewit 30.0, a request with two different X-Opaque-Id headers, or with an empty or very long X-Request-Id, is a 400, as in OpenSearch.
---

Edgewit 30.0 [follows a request](../../guides/following-a-request/) by its `X-Request-Id`, and refuses names that cannot be followed. Nothing changes on disk, and in a
cluster the nodes can be upgraded one by one.

## Names of requests

| Request | Before | Since 30.0 |
|---|---|---|
| `X-Opaque-Id` or `X-Request-Id` twice, with different values | works, with the first | 400 `multiple values for single-valued header [X-Opaque-Id].` |
| `X-Request-Id` without a value | works | 400 `X-Request-Id should not be null or empty` |
| `X-Request-Id` of more than 128 characters | works | 400 `X-Request-Id length [212] exceeds maximum allowed length [128]` |

A proxy that adds its own `X-Request-Id` to the one of the client is the usual cause of two values. Let it replace the header; in nginx
`proxy_set_header X-Request-Id $request_id;` does. For long ids, raise the limit, up to 1024:

```sh
curl -X PUT localhost:9200/_cluster/settings -H 'Content-Type: application/json' \
  -d '{"persistent": {"http.request_id.max_length": 256}}'
```

## More than 1,024 templates at once

An `_msearch/template` with more than 1,024 searches is a 400. Send them in parts, or raise `search.max_multi_search_template_requests`.
