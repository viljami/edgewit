# 0270. Payloads and term frequencies

Status: accepted. Spec §4.

## Context

`delimited_payload` and `type_as_payload` put bytes with a word, and `delimited_term_freq` says how often a word counts: `red|3` counts as three times `red`. Edgewit refused them, because its tokens had no room for either, and its token filters could not fail.

## Decision

- **A token has a payload and a frequency.** A filter that copies a token keeps both; one that makes a new token starts with no payload and a frequency of 1, as Lucene's attributes do.
- **A word that counts several times is in the index as often, at its place.** The scores, `_termvectors`, and `_explain` read it without a change, and nothing changes on disk. Equal places take no room there, but time when they are written. So the frequencies of a document add up to at most 100,000; one with more is a 400 that says so.
- **Payloads are not written to the index.** `_termvectors` splits the text of a document again (ADR 0227), and finds the payloads then. No query of OpenSearch reads them, except by a script.
- **A filter can refuse a text**, with Java's reason. The tokens before it stay, so a `limit` that stops reading there never sees it. A document is refused with the reason itself; a query with a `query_shard_exception` that has it as its cause. An index without such a filter analyzes no text twice.
- **A field that keeps the places of its words refuses frequencies other than 1**, as Lucene does: `index_options` must be `freqs` or `docs`, and `term_vector` at most `yes`.

## How it was compared

OpenSearch 3.10.1 and Edgewit got the same 217 requests: definitions, texts, documents, queries, `_termvectors`, and the filters before and after 27 others. They differ in what follows, and in what ADR 0227 and 0266 list.

## Where Edgewit differs

- A float in hexadecimal digits (`a|0x1p3`) is refused.
- An empty `delimiter` of `delimited_payload` is a 400, not a 500. One outside the Basic Multilingual Plane is refused; OpenSearch takes half of it.
- With `index_options: docs`, a frequency changes nothing. OpenSearch refuses it when the word was there before in the same segment, so the answer depends on the documents before.
- The limit of 100,000. OpenSearch's is 2,147,483,647 for each field.
