---
version: 26.0.0
---

[PPL draws charts](../../guides/ppl/#chart-groups-over-time). `timechart` and `chart` count groups and split them by a field, `bin` puts numbers and times into ranges, `streamstats` adds up to each row, `expand`, `mvexpand`, `mvcombine` and `nomv` take lists apart and make them. **SQL and PPL now show every value of a field that has several**, and `nested` fields as lists. They showed the first value only. PPL has [41 more functions](../../guides/ppl-functions/), such as `split`, `mvindex`, `transform`, `json_extract` and `cidrmatch`, and its `replace` reads a regular expression (see [Upgrading to 26.0](../../project/upgrading-to-26/))
