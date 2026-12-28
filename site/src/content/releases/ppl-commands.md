---
version: 25.11.0
---

[PPL has 14 more commands](../../guides/ppl/). `parse`, `grok` and `rex` read fields out of log lines, `eventstats` puts the values of a group beside each row, `trendline` smooths a series, `addtotals` and `addcoltotals` add up, and `*` stands for any part of a name in `fields` and `rename`. An expression with `\d` or `\w` now works in SQL's and PPL's strings: the backslash was lost, and the expression found nothing
