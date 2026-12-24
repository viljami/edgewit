---
title: Upgrading to 11.0
description: Edgewit 11.0 follows OpenSearch in wildcards, geohashes, query strings and norms, a mail login names the server it is for, and alerting and two field types have limits. What to check before you upgrade.
---

Six things may need a change:

- [The login of a mail server](#the-login-of-a-mail-server) names its host, or the node does not start.
- [Requests with `expand_wildcards`](#wildcards-and-closed-indices), and wildcards that should show closed indices.
- [Points written as geohashes](#geohashes): write them once more.
- [Documents with values that are now refused](#values-that-are-refused).
- [Query strings](#query-strings) with a lone `*`, or with `minimum_should_match`.
- [Mappings with `norms` or `store`](#norms-and-store).

[Alerting](#limits-of-alerting) and [two field types](#limits-of-documents) have limits now, which close ways in which one user could stop a
node. Nothing changes on disk, and a cluster is upgraded [node by node](../../guides/upgrading-a-cluster/) as before.

## The login of a mail server

This concerns [notifications by email](../../guides/notifications/#send-email) with a password. In 10.0 the login went to whatever server the mail account named, and anyone who may change that account could have it sent to
their own. Now the login names its server, and no other gets it. A node whose login has no `host` does not start. Add it
before you upgrade; 10.0 does not know the setting, so do it on each node together with the new version:

```toml
[notifications.email.mail]
host = "smtp.example.com"
username = "edgewit"
password_file = "/run/secrets/smtp"
```

As a variable it is `EDGEWIT_NOTIFICATIONS__EMAIL__MAIL__HOST`. Change the password if people you don't trust with it could
change notification channels in 10.0.

## Wildcards and closed indices

`logs-1` is open and `logs-2` closed:

| Request | 10.x | 11.0 |
|---|---|---|
| `GET /logs-*`, `/logs-*/_mapping`, `/logs-*/_settings`, `/_resolve/index/logs-*` | both | `logs-1` |
| the same with `expand_wildcards=open,closed` | both | both |
| `DELETE /logs-*?expand_wildcards=closed` | deletes both | deletes `logs-2` |
| `DELETE /logs-*?expand_wildcards=none` | deletes both | deletes nothing |
| `GET /logs-*/_search?expand_wildcards=all` | searches `logs-1` | a 400; add `ignore_unavailable=true` |

During a rolling upgrade the nodes on 10.x still read `closed`, `hidden` and `none` in the old way. Delete with them after the last node is
upgraded.

## Geohashes

A `geo_point` written as a geohash is now the south-west corner of its cell, as in OpenSearch, not the centre. A geohash of 12
letters moves by up to 2 cm, one of 5 letters by up to 3.5 km. Documents that are there keep the old point until they are
written again:

```bash
curl -X POST "http://<host>:9200/places/_update_by_query?conflicts=proceed"
```

## Values that are refused

As in OpenSearch, a `geo_point` refuses a geohash with capital letters, and a `null` in a list of points. The answer
[names the reason](../../guides/mappings/#one-bad-value) in `caused_by`. To keep such documents without the value, set `ignore_malformed`.

## Query strings

| `query_string` | 10.x | 11.0 |
|---|---|---|
| `*` with `fields: ["user"]` | every document, score 1 | the documents with a `user`, scored with its `^boost` |
| `+dog` with `minimum_should_match: 1` | the documents with `dog` | nothing: no clause is optional |

For every document, write `*:*`.

## `norms` and `store`

| Mapping | 10.x | 11.0 |
|---|---|---|
| `"norms": false` on a `text` field | no effect | the length of the text does not count: other scores, the same documents |
| `norms` on a number, date, `boolean`, `ip` or another type without words | no effect | a 400: `unknown parameter [norms]` |
| an update that turns `norms` on, or changes `store` | taken | a 400: `Cannot update parameter [norms]` |

Indices that exist open as before, and `norms: false` counts in them at once. Take `norms` out of index templates that set it on fields without words:
an index can no longer be created from them.

## Limits of alerting

| | 10.0 | 11.0 |
|---|---|---|
| Alerts of one monitor | no limit | 10,000; a run that would make more fails |
| Messages of one run | one for each bucket | above 50 buckets, one about all of them, as in OpenSearch |
| Size of a message | no limit | 1 MiB, and 16 MiB for all of a run |
| Open sections in a template | no limit | 50 |
| All monitors, and all channels | no limit | 10 MiB each |

## Limits of documents

Two of the field types that are new in 10.0 have limits now. A document past one is a 400, and the ones you have stay as they are.

| | 10.0 | 11.0 |
|---|---|---|
| Different paths in the `flat_object` fields of a document | no limit | 100,000, and 16 MiB for the paths of all its values |
| Corners of an area in a `geo_shape` | no limit | 100,000, with those of its holes |
