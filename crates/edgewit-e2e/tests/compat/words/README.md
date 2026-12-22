# Word lists for the language analyzers

Each `<language>.txt` comes from [snowball-data](https://github.com/snowballstem/snowball-data) as of
2021-01-20 (all of its English list, every second word of its Finnish one, about 6,000 words of the others), under the
BSD licence in `LICENSE`. The first lines hold the language's stop words and words picked by hand. Do not add a list whose
directory in snowball-data has a `COPYING` file, such as the later Finnish one: those hold words from Wikipedia under a
share-alike licence.

The lists of the other languages (Arabic, Armenian, Basque, Bengali, Brazilian, Bulgarian, Catalan, Czech, Estonian,
French, Galician, Greek, Hindi, Indonesian, Latvian, Lithuanian, Persian and Sorani) are therefore our own: Lucene's stop words and random
syllables with the endings that the stemmer of the language looks for.

`*.stems.txt` holds, line by line, the token OpenSearch 3.10.1's analyzer makes of each word, `-` where it makes none.
`compat/analyze_languages.rs` checks them on both servers.
