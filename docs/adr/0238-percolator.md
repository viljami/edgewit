# 0238. `percolator`

Status: accepted. Spec §4 (mappings, queries).

## Context

A `percolator` field keeps a query, and the query `percolate` finds the saved queries that match a document: the search the other way
round, for alerts, saved searches and sorting documents into groups. OpenSearch indexes the terms and ranges of each saved query in hidden
fields, keeps the query as bytes, and puts the document into an index in memory.

## Decision

- **The query stays in `_source`.** A search parses the ones worth a try. Nothing else on disk knows a query's form, so a later version may
  read old ones differently without a migration.
- **One list of words finds a query.** `words` picks what a document must have to match: the terms of one clause that has to match, the clause
  with the fewest and then the longest, or those of every alternative. A document that has none of them cannot match. A query
  without words gets a marker and is tried every time.
- **A column of numbers rules it out.** The words that a document must all have, up to 32, are kept as their Murmur3 hashes. A saved query is
  read only when one of the documents has them all. Two words with one hash cost a trial and change no answer.
- **The words are keyword terms of the field itself**, a field name and a value with a zero byte between. No hidden fields appear in the mapping,
  and storage and node messages stay as they are.
- **No numeric ranges among them.** OpenSearch indexes those too. A saved query that has nothing but a range is tried with every document.
- **Checked when it is saved**, by compiling it on an empty index with the mapping, so a mistake is a 400 for whoever makes it.
- **The documents of the request are an index in memory** whose document numbers are the slots, as the objects of a `nested` query are (ADR 0117).
- **A document in another index is read before the search**, as an `indexed_shape` is (ADR 0199): by a `GET` with the caller's rights.
- **A role's `fls` does not hide which queries match.** The document is the caller's own, and the saved query is one the role may read.

## Checked

7 compat snapshots recorded on OpenSearch 3.10.1, 130 requests sent to both servers, and 4,600 random saved queries against 150 requests with 1 to 3
random documents. Of about 34,000 matches 163 differed, all through differences that Edgewit's searches have anyway (`exists` on a
`nested` field from outside, the score of a boolean given twice). Left out of the count: queries with `match_phrase_prefix`, `rank_feature` or an
empty value, which OpenSearch's index in memory answers otherwise than its searches do. A cluster of two nodes answers the same.

100,000 saved queries of two words, a city and a highest price, and 10,000 of a price alone, in one shard and one segment; the median of 12
searches in ms, the better of 2 runs:

| Request | Edgewit | OpenSearch 3.10.1 |
|---|---|---|
| 1 document of 20 words, 100,000 queries | 5 | 6 |
| 100 such documents at once | 62 | 2,401 |
| 1 document, 10,000 queries of a range alone | 33 | 8 |

Without the column of numbers the first took 27 ms. The larger index took 5 MB, OpenSearch's 15 MB.

## Consequences

- Alerts can run on writes: percolate a document when it arrives, in place of running every search on a schedule.
- A mapping whose field is added later does not change the words of a query saved before. A `query_string` over all fields has to be saved again to
  find the new field, as in OpenSearch.
