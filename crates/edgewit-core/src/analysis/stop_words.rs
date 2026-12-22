//! The words the language analyzers leave out: one file for each language, its words sorted.
//!
//! All are Lucene's lists. The Armenian, Basque, Catalan, Estonian, Lithuanian and Turkish ones are under the Apache
//! licence 2.0, the Catalan one from <https://github.com/vcl/cue.language>. The others are under the BSD licence: the
//! Romanian one is by Jacques Savoy (<http://members.unine.ch/jacques.savoy/clef/index.html>), the rest are Snowball's,
//! copyright (c) 2001 Dr Martin Porter and (c) 2002 Richard Boulton (<https://snowballstem.org/license.html>).

use std::sync::LazyLock;

/// A language's words, sorted.
pub type StopWords = LazyLock<Vec<&'static str>>;

macro_rules! lists {
    ($($name:ident: $file:literal,)*) => {
        $(pub static $name: StopWords =
            LazyLock::new(|| include_str!($file).split_whitespace().collect());)*

        /// Every list.
        #[cfg(test)]
        pub static ALL: &[&StopWords] = &[$(&$name),*];
    };
}

lists! {
    ARMENIAN: "stop_words/armenian.txt",
    BASQUE: "stop_words/basque.txt",
    CATALAN: "stop_words/catalan.txt",
    DANISH: "stop_words/danish.txt",
    DUTCH: "stop_words/dutch.txt",
    ESTONIAN: "stop_words/estonian.txt",
    FINNISH: "stop_words/finnish.txt",
    FRENCH: "stop_words/french.txt",
    GERMAN: "stop_words/german.txt",
    HUNGARIAN: "stop_words/hungarian.txt",
    IRISH: "stop_words/irish.txt",
    ITALIAN: "stop_words/italian.txt",
    LITHUANIAN: "stop_words/lithuanian.txt",
    NORWEGIAN: "stop_words/norwegian.txt",
    PORTUGUESE: "stop_words/portuguese.txt",
    ROMANIAN: "stop_words/romanian.txt",
    RUSSIAN: "stop_words/russian.txt",
    SPANISH: "stop_words/spanish.txt",
    SWEDISH: "stop_words/swedish.txt",
    TURKISH: "stop_words/turkish.txt",
}
