# 0267. Hunspell dictionaries

Status: accepted. Spec §4, §6.

## Context

`hunspell` finds the dictionary form of a word with the files that LibreOffice and Firefox check spelling with. It is the only stemmer that OpenSearch has without a plugin for languages such as Polish, Slovak and Ukrainian. Edgewit refused it by name.

## Decision

- **A port of Lucene 10.6's `Dictionary`, `Stemmer` and `HunspellStemFilter`**, in a crate of its own (`edgewit-hunspell`), without its checking and suggesting. No crate on crates.io gives the stems, and another reading of the format would give other tokens than OpenSearch.
- **`path.analysis` is the folder that OpenSearch's `config` is for analyzers**: `hunspell/<locale>/` in it has one `.aff` and any number of `.dic` files, and `settings.yml` or `settings.json` may set `ignore_case`. `ref_path` names a folder in it that has its own `hunspell`. By default it is `<data_dir>/analysis`, like the databases of the `geoip` processor, so a container needs no second volume. It stays plain in an encrypted data directory, because people put the files there.
- **Edgewit ships no dictionary.** Their licences differ, and many are GPL.
- **A dictionary is read when an index or a request first names it**, once per process, and kept. A changed file counts after a restart.
- **An index that exists survives without its dictionary, but nothing uses it**: its shards do not open, and a request on them is a 500 that names the folder. Words indexed without their stems would stay in the index unseen. The node and other indices work. Only a node that must replay writes of such an index after a crash does not start.
- **A word has 64 stems at most**, so that a text cannot fill the memory. Of 900,000 words of 15 languages none had more than 6.

## How it was compared

With OpenSearch 3.10.1, all answers equal but for the first difference below:

- 900,000 words, 60,000 for each of 15 languages: words of the lists, with other endings, beginnings and capitals.
- 1,300 made-up dictionaries of random rules, 600 words each.
- 343 requests to an index: tokens, scores, phrases, highlighted hits, term vectors, with the filter before and after others.

The dictionaries of the languages are not in the repository. 90 small ones with OpenSearch's answers are its tests.

## Where Edgewit differs

- **Later stems are whole.** Lucene writes the first stem of a word over the word, and then reads the others that lie in it: Hungarian `kioktatást` gives `oktat` and `oktatatás`. Edgewit gives `oktat` and `kioktatás`.
- **Prefixes end.** With `COMPLEXPREFIXES` Lucene takes off prefixes without a limit, and a dictionary whose prefix leaves a word as long as it was stops OpenSearch's node with a stack overflow. Edgewit takes off 5.
- The error for a dictionary that cannot be read has the reason as its cause. OpenSearch writes it to its log.
- The node settings `indices.analysis.hunspell.dictionary.*` are missing: `ignore_case` goes into the dictionary's own file, and `lazy` has no use.
