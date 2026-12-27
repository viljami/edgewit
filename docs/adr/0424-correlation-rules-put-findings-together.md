# 0424: Correlation rules put findings together

- Date: 2026-12-27
- Extends: [ADR 0423](0423-detectors-hold-new-documents-against-sigma-rules.md)

## Context

One finding says little: somebody failed to sign in. Together with a DNS question from the same address a minute before, it is a
story. OpenSearch's security analytics has correlation rules for that. A rule names queries for logs of several types, and optionally a
field in each whose value has to be the same. Findings whose documents match, within a time window, belong together.

The plugin keeps each finding as a vector in a Lucene index, whose first two numbers are a counter and whose third is the time, and
asks for nearest neighbours. In 3.10.1 the counter hardly moves, so `findings/correlate` answers every correlated finding that was found at
about the same time, also those that have nothing to do with the one asked about.

## Decision

- **Pairs are kept, not vectors.** After a run of a detector has written its findings, each correlation rule looks for others that belong to them, and
  `.opensearch-sap-correlation-history-<yyyy.MM>.01-1` gets a document for each pair: the two findings, their types, the rules and the time of the
  later one. Months are deleted after 60 days, as findings are.
- **The id of a pair is that of its findings, the later one first**, so two detectors that see each other's findings at once write the same document.
- **Both sides of a rule are treated alike.** Every query of a rule searches the documents of the findings of its type; two findings belong together
  when each is in what a query found, and the fields, where both queries have one, share a value. The plugin ignores the query of the side that
  comes last when it has a field, so there the answer depends on which finding came first.
- **`findings/correlate` walks the pairs.** It answers the findings that are linked to the one asked about, also through others. The score is the
  plugin's: `1 / (1 + s²)`, with `s` the whole seconds between the two.
- **A correlation rule searches as the user who wrote it**, who needs to be allowed to search its indices. Otherwise a rule would tell what is in
  documents that its author may not read.
- **A rule that fails is logged, and the findings stay.** Correlating happens after they are kept.
- **Limits:** 100 rules with at most 10 queries, because each run with a finding asks them all. A rule looks at the last 1000 findings around the new ones
  and puts each together with the 100 that are closest in time.

## Left out

- Alerts of correlation rules: a rule with a `trigger` is a 400 that says so. The alert of the detector is there already.
- Correlations without a rule, by the tags of known groups of attackers. They are off by default in OpenSearch.

## Differences that stay

- A finding that is not there is a 404 and `nearby_findings=0` a 400; OpenSearch answers a 500 to both.
- A rule without a name, or a query without `index`, `category` or anything to look for, is a 400. OpenSearch answers a 500 or keeps a rule that never matches.
- `findings/correlate` leaves out findings that only happened at the same time.
