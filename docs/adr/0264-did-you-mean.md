# 0264. Did you mean

Status: accepted. Spec §4.

## Context

OpenSearch answers a misspelled name with the names near it: `unknown query [mtach] did you mean [match]?` Edgewit named only what it did not know. Of 120 misspelled requests that we compared with OpenSearch 3.10.1, 68 got a
hint there.

## Decision

- **The names come from OpenSearch**, dumped from its registries: 55 queries, 59 aggregations, the fields of 91 objects and 206 settings of an index (`suggest::known`). The answer is then the same, also where the near name is one that Edgewit refuses by name.
- **As near as in OpenSearch** (`suggest::did_you_mean`, so far only for sorts): more than half the letters for a name, seven in ten for a setting, the nearest first.
- **One function makes the error of an unknown field** (`suggest::unknown_field`), where 24 places had their own.
- **Errors of unknown queries and aggregations have their cause**, `named_object_not_found_exception`, which was missing.
- **`_aliases` and `_reindex` answer an unknown part as OpenSearch does**: an `x_content_parse_exception` with its position, not an `illegal_argument_exception`.

## Where Edgewit differs

- **Parameters in the URL** are suggested from those that the route takes. OpenSearch takes the ones that it has read before it fails: `?timeot=1s` on `_search` gets no hint there, and `?formt=x` gets `format` on every route.
- Settings that are equally near come in the order of the alphabet, in OpenSearch in the order of a hash table.
- The names are those of OpenSearch without plugins, and `knn`. With all its plugins OpenSearch also suggests theirs: `[terms_st] did you mean any of [terms_set, term_stat, terms]?`.
- A setting that OpenSearch knows and Edgewit does not gets no hint, for it is spelled right.
