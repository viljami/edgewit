---
version: 12.0.0
---

**Breaking:** a lone `*` in a `query_string` is the documents that have one of its fields, not every document, and
`minimum_should_match` counts no required clause. `exists` takes a pattern such as `user.*`, which found nothing. A query's
`analyzer` cuts the text for numbers, dates and addresses too, and `"007"` is a number.
[Upgrading to 12.0](../../project/upgrading-to-12/#query-strings)
