---
version: 39.2.1
---

[Painless scripts](../../guides/scripts/) answer like OpenSearch in more of the rare cases: regular expressions that Java refuses are refused, with the place
of the mistake, and those with `\v`, `\H`, `\0101` or `\cA` match the same texts. `BigInteger`s are compared with `<` and `==`, sets of times keep Java's order,
and `toArray` and `System.arraycopy` check what goes into an array
