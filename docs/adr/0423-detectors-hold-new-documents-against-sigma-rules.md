# 0423: Detectors hold new documents against Sigma rules

- Date: 2026-12-27
- Changes: [ADR 0309](0309-alerts-about-single-documents.md)

## Context

OpenSearch's security analytics plugin reads [Sigma](https://sigmahq.io/) rules, holds logs against them as they come in, and keeps
findings and alerts. It is built on the alerting plugin: a detector becomes a workflow of document-level monitors, and each rule a query
string. The plugin also ships 2,200 rules, threat intelligence feeds, mappings of log fields to a common schema, and correlations.

Edgewit has document-level monitors (ADR 0309). A device at the edge is where somebody tries passwords, so it should notice by itself.

## Decision

- **A detector is a document-level monitor whose queries are rules.** The job, the schedule, the positions in each shard, the user it
  searches as, the triggers, the messages and the 60 days that findings are kept are those of monitors.
- **Rules run in the process, not as searches.** `edgewit-sigma` turns a rule into an expression, and each new document is read once and
  held against all rules. The plugin's query strings depend on the mapping of the field: with a `text` field `cmd|contains` finds
  single words, and with a `keyword` field `cidr` finds nothing. Read from the document, a rule means what Sigma says.
- **A rule finds a field by the name in the rule, or by its name in the Elastic Common Schema**, from the plugin's own tables for its 23
  types of logs. A field alias in the index works too. So nobody has to make mappings first, and Edgewit leaves out that API.
- **No rules come with it.** They would be old on the day of a release, and most are about Windows. Somebody posts the rules they want,
  as they are at SigmaHQ. A detector that names `pre_packaged_rules` is a 400 that says so.
- **What is kept is in the file of the monitors**, so the size limit, the atomic change and the copy on every node are the same. A cluster takes rules
  and detectors once every node knows them, because an older one would drop them.
- **Alerts and findings have indices of their own**, `.opensearch-sap-alerts`, `.opensearch-sap-alerts-history-<yyyy.MM>.01-1` and
  `.opensearch-sap-findings-<yyyy.MM>.01-1`, so `_plugins/_alerting` does not show them. The plugin has a set for each type of logs.
- **A run looks for 15 seconds at most** and the next one goes on behind it. At most 1000 rules and 10 triggers for a detector, 5000 rules and
  1000 detectors.
- **A change of monitors no longer holds the cluster's metadata lock while it notes where the monitor starts.** That note may create an
  index, which needs the lock: writing a document-level monitor in a cluster waited for itself until the request timed out.

## Left out

- Conditions that count documents (`| count() by user > 3`): a rule is about one document. A 400 says so. A monitor over buckets counts.
- Threat intelligence, custom types of logs, and the mappings API.
- Correlations between findings: [ADR 0424](0424-correlation-rules-put-findings-together.md).

## Differences that stay

- `gt`, `gte`, `lt`, `lte`, `windash`, `cidr` on a `keyword`, `base64offset` with spaces, and `not` around `not` find what they say. In OpenSearch 3.10.1 they find
  nothing or too much.
- A missing name, type or schedule is a 400, not a 500. So is an empty `inputs`, which OpenSearch never answers.
- Acknowledging an alert that is not there names it under `missing`; OpenSearch answers a 500 when no alert is found.
- `last_update_time` and `enabled_time` have milliseconds, not nanoseconds.
- A new version of a rule counts up from the one before; the plugin always says 1.
- An unquoted `y` or `n` in a rule is `true` or `false`, as in YAML 1.1. Quote it.
