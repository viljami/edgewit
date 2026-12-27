---
title: Security analytics
description: Hold every new log line against Sigma rules and get told about failed sign-ins and worse, with the API of OpenSearch's security analytics plugin.
---

A detector (25.10.0) watches an index. It holds each new document against [Sigma](https://sigmahq.io/) rules, the open format that
security people share detection rules in. What matches is a finding, and a finding can become an alert and a message. The API is that of OpenSearch's
security analytics plugin.

It runs where the logs are: a device can tell you about a break-in attempt while its line to the centre is down.

## Add a rule

A rule is YAML. This one finds failed sign-ins as `root` or `admin` that do not come from your own network:

```sh
cat > failed-sign-in.yml <<'YAML'
title: Failed sign-in as an administrator
id: 25b9c01c-350d-4b95-bed1-836d04a4f324
status: experimental
description: Somebody tried a wrong password for root or admin
author: ann
date: 2026/12/27
tags:
  - attack.credential_access
logsource:
  product: linux
  service: sshd
detection:
  failed:
    event: failed
    user:
      - root
      - admin
  office:
    source.ip|cidr: 10.0.0.0/8
  condition: failed and not office
level: high
YAML
curl -X POST 'localhost:9200/_plugins/_security_analytics/rules?category=linux' \
  -H 'Content-Type: application/yaml' --data-binary @failed-sign-in.yml
```

The answer has the `_id` of the rule. `category` is the type of the logs; `GET _plugins/_security_analytics/rules/categories` lists all.

**No rules come with Edgewit.** [SigmaHQ](https://github.com/SigmaHQ/sigma/tree/master/rules) has thousands. Post the files you want as they are.

## Make a detector

The index has to be there first. The detector looks at what is written from then on:

```sh
curl -X PUT localhost:9200/logins
curl -X POST localhost:9200/_plugins/_security_analytics/detectors -H 'Content-Type: application/json' -d '{
  "name": "Sign-ins",
  "detector_type": "linux",
  "enabled": true,
  "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
  "inputs": [{"detector_input": {
    "description": "The sign-ins of this device",
    "indices": ["logins"],
    "custom_rules": [{"id": "<the _id of the rule>"}],
    "pre_packaged_rules": []
  }}],
  "triggers": [{
    "name": "high or worse",
    "severity": "1",
    "sev_levels": ["high", "critical"],
    "actions": [{
      "name": "tell",
      "destination_id": "ops-slack",
      "message_template": {"source": "{{#ctx.alerts}}{{#sample_documents}}{{_source.user}} from {{_source.source.ip}}{{/sample_documents}}{{/ctx.alerts}}"}
    }]
  }]
}'
```

`ops-slack` is a [notification channel](../notifications/). Leave `actions` out to only keep alerts. A trigger can ask for `sev_levels`,
`tags`, `types` and `ids` of rules; one that asks for nothing is about every finding.

Try it:

```sh
curl -X POST 'localhost:9200/logins/_doc?refresh=true' -H 'Content-Type: application/json' -d '{
  "event": "failed", "user": "root", "source": {"ip": "203.0.113.7"}
}'
```

Within a minute it is there:

```sh
curl 'localhost:9200/_plugins/_security_analytics/findings/_search?detectorType=linux'
curl 'localhost:9200/_plugins/_security_analytics/alerts?alertState=ACTIVE'
```

A finding names the rules that matched and shows the document as you may read it. When you have seen to an alert, say so:

```sh
curl -X POST localhost:9200/_plugins/_security_analytics/detectors/<id>/_acknowledge/alerts \
  -H 'Content-Type: application/json' -d '{"alerts": ["<the id of the alert>"]}'
```

## How a rule finds its field

By any of these, so most indices work as they are:

- the name in the rule, such as `Image`,
- the name of that field in the Elastic Common Schema, such as `process.exe` for Linux, from the tables of OpenSearch's plugin for the type of logs,
- a [field alias](https://docs.opensearch.org/3.10/field-types/supported-field-types/alias/) in your mapping, when your field has another name.

A value matches as a whole and with its case. Say `user|contains: adm` or `user: 'adm*'` for a part. The modifiers `contains`, `startswith`, `endswith`, `all`,
`re`, `cidr`, `base64`, `base64offset`, `wide`, `windash`, `lt`, `lte`, `gt` and `gte` work.

## See what belongs together

One failed sign-in is noise. After a DNS question for a strange name from the same address, it is a story. A correlation rule
says which findings belong together. This one is about an address that is in both logs, `source.ip` in one and `client` in the other, within ten
minutes:

```sh
curl -X POST localhost:9200/_plugins/_security_analytics/correlation/rules -H 'Content-Type: application/json' -d '{
  "name": "Same address in DNS and sign-ins",
  "time_window": 600000,
  "correlate": [
    {"index": "logins", "category": "linux", "field": "source.ip"},
    {"index": "dns", "category": "dns", "field": "client"}
  ]
}'
```

`category` is the type of the detector that found it, so each type of logs needs a detector. `query` in place of `field`, or with it, narrows the documents:
`"query": "user:root"`. The rule looks at what is found from then on.

List the pairs of a time, in milliseconds since 1970, or ask what is linked to one finding, also through others:

```sh
curl "localhost:9200/_plugins/_security_analytics/correlations?start_timestamp=$(date -d '1 hour ago' +%s000)"
curl 'localhost:9200/_plugins/_security_analytics/findings/correlate?finding=<id>&detector_type=linux'
```

The second has a `score` for each finding, which is 1 for the same second and falls with the time between them. Look further than five minutes with
`time_window`.

## Change a rule

A rule that a detector uses changes only with `forced=true`; the detector then uses the new one.
`DELETE …/rules/{id}?forced=true` also takes it away from its detectors.

```sh
curl -X PUT 'localhost:9200/_plugins/_security_analytics/rules/<id>?category=linux&forced=true' \
  -H 'Content-Type: application/yaml' --data-binary @failed-sign-in.yml
```

## Who may do what

| Permission | Allows |
|---|---|
| `cluster:admin/opensearch/securityanalytics/rule/{write,search,delete}`, `…/rules/categories` | Write, find and remove rules |
| `cluster:admin/opensearch/securityanalytics/detector/{write,get,search,delete}` | Write, see, find and remove detectors |
| `cluster:admin/opensearch/securityanalytics/findings/get` | See findings |
| `cluster:admin/opensearch/securityanalytics/alerts/{get,ack}` | See and acknowledge alerts |
| `cluster:admin/index/correlation/rules/{create,delete}`, `cluster:admin/opensearch/securityanalytics/correlation/rule/search` | Write, remove and find correlation rules |
| `cluster:admin/opensearch/securityanalytics/correlations/{list,findings}` | See which findings belong together |

A detector and a correlation rule search as the user who last wrote them, and that user must be allowed to search their indices.
Documents and fields that are hidden from the user are hidden from them.

:::caution
Whoever may see findings and alerts sees that a rule matched, and in which index, whatever roles they have. The document itself is shown
only to those who may read it.
:::

## Limits

- Rules that count documents, such as `selection | count() by user > 3`, are refused. A [monitor over buckets](../alerting/) counts.
- Threat intelligence, custom types of logs and the mappings API are not there. A correlation rule makes no alerts: a `trigger` in it is refused.
- A detector has at most 1000 rules and 10 triggers. There can be 5000 rules and 1000 detectors, and together with all monitors they have at most 10 MiB.
- A run looks at documents for 15 seconds, and the next one goes on where it stopped. More rules make a run slower.
- There can be 100 correlation rules with at most 10 queries. A rule looks at the last 1000 findings around a new one, and links it to at most 100.
- Findings, pairs of them and alerts that are over are kept for 60 days.
