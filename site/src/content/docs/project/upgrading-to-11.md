---
title: Upgrading to 11.0
description: In Edgewit 11.0 a mail login names the server it is for, and alerting, metrics and two field types have limits. What to change before you upgrade.
---

Edgewit 11.0 closes ways in which one user could stop a node or get the password of your mail server. Nothing changes on disk,
nothing has to be reindexed, and a cluster is upgraded [node by node](../../guides/upgrading-a-cluster/) as before.

You have to do something only if you send [notifications by email](../../guides/notifications/#send-email) with a password.

## The login of a mail server

In 10.0 the login went to whatever server the mail account named, and anyone who may change that account could have it sent to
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

## Limits of metrics

These hold for the [endpoints of OpenTelemetry and Prometheus](../../guides/metrics/). A request past one is a 400. Metrics
programs send far less by default, so there is nothing to change.

| | 10.0 | 11.0 |
|---|---|---|
| Size of a data point | no limit | 256 KiB |
| Entries of a list in a request | no limit | 1,000,000 |
| Requests that are read at the same time | no limit | one for each core; the others wait |
