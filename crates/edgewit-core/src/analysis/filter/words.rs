//! A set of words that a filter looks tokens up in, as Lucene's `CharArraySet`.

use std::collections::HashSet;

use super::letters::lowercase;
use crate::analysis::{language::Language, params::Params, refusal::Refusal};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Words {
    /// In lower case when the case is ignored.
    words: HashSet<String>,
    ignore_case: bool,
}

impl Words {
    pub fn new<T: AsRef<str>>(words: impl IntoIterator<Item = T>, ignore_case: bool) -> Self {
        Self {
            words: words
                .into_iter()
                .map(|word| {
                    if ignore_case {
                        lowercase(word.as_ref())
                    } else {
                        word.as_ref().to_owned()
                    }
                })
                .collect(),
            ignore_case,
        }
    }

    #[must_use]
    pub fn contains(&self, word: &str) -> bool {
        if self.ignore_case {
            self.words.contains(&lowercase(word))
        } else {
            self.words.contains(word)
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
}

/// The words of `lines`.
pub fn of_lines(lines: Vec<(usize, String)>) -> impl Iterator<Item = String> {
    lines.into_iter().map(|(_, word)| word)
}

/// `name`, which is `stopwords` or its like: a list whose members may be the names of lists, such as `_french_`, or `_none_`. `None` when it is not
/// given.
///
/// # Errors
///
/// Edgewit's `illegal_argument_exception` for a list in a file and for the one list it does not have.
pub fn stop_words(
    params: &Params,
    name: &str,
    ignore_case: bool,
) -> Result<Option<Words>, Refusal> {
    params.refuse(&[&format!("{name}_path")])?;
    let Some(given) = params.lines(name) else {
        return Ok(params.has(name).then(Words::default));
    };
    let given: Vec<String> = of_lines(given).collect();
    if given.iter().any(|word| word == "_thai_") {
        return Err(crate::analysis::params::not_supported(
            "stop words [_thai_]",
            &format!("list the words in [{name}]"),
        )
        .into());
    }
    if given == ["_none_"] {
        return Ok(Some(Words::default()));
    }
    let mut words: Vec<String> = Vec::new();
    for word in given {
        match named(&word) {
            Some(list) => words.extend(list.iter().map(|&word| word.to_owned())),
            None => words.push(word),
        }
    }
    Ok(Some(Words::new(words, ignore_case)))
}

/// The list that `name` stands for.
fn named(name: &str) -> Option<&'static [&'static str]> {
    let language = name.strip_prefix('_')?.strip_suffix('_')?;
    Language::ALL
        .into_iter()
        .filter(|known| *known != Language::Cjk)
        .find(|known| known.name() == language)
        .map(Language::stop_words)
}
