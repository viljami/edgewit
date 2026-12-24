---
version: 13.0.0
---

[`locale`](../../guides/mappings/#months-in-another-language) on date fields and in the ingest processors `date` and
`date_index_name`: names of months and weekdays in 188 languages, as OpenSearch 3.10.1 has them. The setting
`index.mapping.coerce` too. **Breaking:** a pipeline that reads or writes `February` needs `"locale": "en"`; without it `MMMM` is `Feb`, in
index names as well. Names of months and `AM`/`PM` count only in their own case. A date without a year is of this year, not of 1970,
and next to a `timezone` the offset in a text is not used
