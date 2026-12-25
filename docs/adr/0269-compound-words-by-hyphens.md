# 0269. Compound words by their hyphens

Status: accepted. Spec §4.

## Context

`dictionary_decompounder` (ADR 0201) finds a listed word anywhere in a compound, so `rat` is a part of `Kinderatlas`. `hyphenation_decompounder` looks only between the places where a word can be hyphenated. Edgewit refused it, because its patterns are in a file.

## Decision

- **A port of Lucene 10.6's `HyphenationTree`, `PatternParser` and `HyphenationCompoundWordTokenFilter`**, with a hash table for the patterns in the place of the ternary tree. `roxmltree` and `encoding_rs`, both in the tree already, read the XML of Apache FOP.
- **`hyphenation_patterns_path` is a file below `path.analysis`** (ADR 0268), read when the index is created and opened. Edgewit ships no patterns: their licences differ.
- **No file is fetched for a document.** A document type other than `hyphenation.dtd` and an entity in another file are refused, as in OpenSearch.
- **Each place looks only at the places that a listed word can reach**, so the time for a long text without spaces grows with its length, not with its square.

## How it was compared

OpenSearch 3.10.1 gave the same tokens for:

- 48,000 compounds of six languages, with up to 5,300 patterns each, and nine sets of settings;
- 300 made-up files of patterns and exceptions, 300 words each;
- 45 files with other encodings, document types, entities and mistakes, and 14 wrong definitions.

The answers of 40 made-up files are unit tests.

## Where Edgewit differs

- **Large files work.** Lucene's tree has room for 65,535 nodes. The 36,709 patterns of German from TeX stop an OpenSearch node with a stack overflow; Edgewit reads them in under 0.1 seconds, in a debug build.
- The error for a file that cannot be read has the reason as its cause.
