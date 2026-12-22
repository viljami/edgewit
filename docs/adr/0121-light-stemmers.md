# 0121. French, German, Italian, Portuguese, Spanish and Swedish analyzers

Status: accepted. Spec §4 (field types), §5 M8, `_analyze`. Builds on ADRs 0113, 0118 and 0119.

## Context

For five of these languages Lucene does not use Snowball's stemmers but the light ones by Jacques Savoy, which take off
fewer endings: between 17 and 61 of 100 words get another stem from Snowball. No crate has them. For Swedish, Lucene uses a
Snowball stemmer older than the one in `waken_snowball` (1.7% of the words differ).

## Decision

- **The light stemmers are written here** (`analysis/stemmer/light.rs`), each as a list of rules: a least length, an
  ending and what replaces it. They follow Lucene's code, which is under Savoy's BSD licence; it is kept beside them.
- **So is the older Swedish stemmer** (`analysis/stemmer/swedish.rs`).
- **The other filters are Lucene's:** French and Italian articles (`l'`, `dell'`) are taken off, and German has one
  spelling of umlauts (`Häuser`, `Haeuser`) and of `ß`.
- **The comparison:** all 182,348 words of Snowball's lists and 150,000 random words. No token, offset or position
  differed. CI compares over 6,000 words of each language. Snowball's French list is partly under a share-alike licence,
  so the French words in CI are our own, as in ADR 0119.

## Consequences

- No existing index changes, because these names were refused before. Upgrade every node of a cluster before creating an
  index with them, as with ADR 0113.
- **Documented divergences:** 16 of OpenSearch's analyzers are still refused: `pattern`, `fingerprint`, and Arabic, Bengali,
  Brazilian, Bulgarian, CJK, Czech, Galician, Greek, Hindi, Indonesian, Latvian, Persian, Sorani and Thai.
