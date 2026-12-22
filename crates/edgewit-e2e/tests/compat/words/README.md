# Word lists for the language analyzers

`finnish.txt` and `english.txt` come from [snowball-data](https://github.com/snowballstem/snowball-data) as of
2021-01-20 (every second word of its Finnish list, all of its English one), under the BSD licence in `LICENSE`. The
first lines hold the Finnish stop words and words picked by hand. Later versions of the Finnish list are not used: they
hold words from Wikipedia under a share-alike licence.

`*.stems.txt` holds, line by line, the token OpenSearch 3.10.1's analyzer makes of each word, `-` where it makes none.
`compat/analyze_languages.rs` checks them on both servers.
