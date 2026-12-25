# 0259. Queries in Base64

Status: accepted. Spec §4.

## Decision

- `wrapper` is decoded while the search is parsed (`search::wrapper`), and the query in it takes its place. Nothing after the parser knows of it.
- The Base64 is read by our own 40 lines, because Jackson, which reads it in OpenSearch, takes blanks between groups of four and a text after the padding, and the `base64` crate does not.

## Where Edgewit differs

- Three `wrapper`s may be inside each other. Each may nest 128 levels, and more of them could use up the stack.
- OpenSearch decodes a `wrapper` after it has parsed the whole search. A mistake in the query inside is the whole error there, and here the cause of the error of the `bool` around it.
- `common` and `template`, the last two queries that OpenSearch knows and Edgewit does not, stay refused: `common` is deprecated, and `template` works only with a search pipeline that asks a model.
