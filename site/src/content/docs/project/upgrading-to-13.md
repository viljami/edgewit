---
title: Upgrading to 13.0
description: Edgewit 13.0 reads the names of months and weekdays as OpenSearch does. What to check in ingest pipelines before you upgrade.
---

Nothing changes on disk. Check the ingest pipelines with a `date` or `date_index_name` processor:

| Pipeline | 12.x | 13.0 |
|---|---|---|
| `MMMM` without `locale` | reads and writes `February` | reads and writes `Feb` |
| `MMMM` with `"locale": "en"` | the same | the same |
| `february`, `FEB`, `pm` | read | a failure: names and `AM`/`PM` count in their own case |
| a date without a year | of 1970 | of this year |
| a text with an offset, next to a `timezone` | the offset counts | the `timezone` counts |

To keep reading `12 February 2026`, add the language:

```json
PUT /_ingest/pipeline/mail
{ "processors": [ { "date": { "field": "sent", "formats": ["d MMMM yyyy"], "locale": "en" } } ] }
```

`date_index_name` names its indices by the same rules. A pattern with `MMMM` and no `locale` starts new ones, `mail-Feb` in place
of `mail-February`.

[Months in another language](../../guides/mappings/#months-in-another-language) shows `locale` on a field.
