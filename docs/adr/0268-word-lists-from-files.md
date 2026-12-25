# 0268. Word lists from files

Status: accepted. Spec §4, §6. Changes how ADR 0267 keeps an index whose dictionary is gone.

## Context

OpenSearch reads the words and rules of analyzers from files in its `config` folder too: `stopwords_path`, `synonyms_path` and nine more. An index or a template with one could not move to Edgewit, which refused each by name. ADR 0267 gave Edgewit a folder for such files.

## Decision

- **Every list that OpenSearch reads from a file**: `stopwords_path`, `common_words_path`, `keep_words_path`, `keywords_path`, `articles_path`, `rules_path`, `word_list_path`, `type_table_path`, `protected_words_path`, `mappings_path` and `synonyms_path`. `stem_exclusion_path`, which OpenSearch ignores, stays refused.
- **A name counts from `path.analysis`**, as it does from `config` in OpenSearch, and cannot lead out of it. So `analysis/synonyms.txt` in a definition from OpenSearch is `<path.analysis>/analysis/synonyms.txt`, and a copy of the folders in `config` works as it is.
- **Files are read as Java reads them**: UTF-8 only, lines that end as on any system, no blank lines, no comments with `#`. When a filter has both a list and a file, the one counts that counts in OpenSearch: the list for `stopwords`, `common_words` and `articles`, the file for the others. `keep` with both is refused.
- **A file is read when the index is created and when it is opened**: after `_close` and `_open`, or a restart. A change of the settings of an open index no longer builds its analyzers again, so it cannot bring half of a changed file in. Dictionaries of `hunspell` are large and stay in memory: they count after a restart.
- **An index that exists survives without its files.** When its analyzers cannot be built, they are built once more with every file empty, and the first error is kept. No shard opens then, and requests get a 500 with that error as the cause. This is one rule for lists and dictionaries, and also covers a file that was changed to something wrong.
- **The rules of a synonyms file have the limit of a new index** at each opening (1,000,000 links, ADR 0147), because the file can grow.

## How it was compared

249 definitions with 22 files, as part of an index and in `_analyze`, gave the tokens and errors of OpenSearch 3.10.1, but for these differences:

- The error for a file that cannot be read has the path and the reason as its cause. OpenSearch writes them to its log.
- An empty `type_table_path` is a filter without rules. OpenSearch answers 500 with a `no_such_element_exception`.
- A wrong rule is an `illegal_argument_exception`, a 400, where OpenSearch has a `runtime_exception`, a 500. This was so for lists before.

## Consequences

- An updateable synonym filter reads its file again only when the index is opened. OpenSearch can also do so with `_plugins/_refresh_search_analyzers`, which Edgewit does not have. A [synonyms set](0161-synonyms-sets.md) changes without either.
- In a cluster every node needs the same files, as in OpenSearch.
