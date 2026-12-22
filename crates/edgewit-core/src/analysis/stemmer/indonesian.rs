//! A stemmer for Indonesian, by Fadillah Z Tala's algorithm, after Lucene 10.6: under the Apache licence 2.0, copyright The Apache Software Foundation.

/// The prefixes taken off, which decide what suffixes may follow.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prefix {
    Ber,
    Di,
    Ke,
    Meng,
    Pe,
    Peng,
    Per,
    Ter,
}

/// A word loses parts as long as it has more than two syllables.
struct Word {
    text: String,
    syllables: usize,
    prefixes: Vec<Prefix>,
}

pub fn stem(word: &str) -> String {
    let mut word = Word {
        text: word.to_owned(),
        syllables: word.chars().filter(|c| is_vowel(*c)).count(),
        prefixes: Vec::new(),
    };
    word.take_suffix(&["kah", "lah", "pun"]);
    word.take_suffix(&["ku", "mu", "nya"]);
    if word.take_prefix(first_prefix) {
        if word.take_derivational_suffix() {
            word.take_prefix(second_prefix);
        }
    } else {
        word.take_prefix(second_prefix);
        word.take_derivational_suffix();
    }
    word.text
}

impl Word {
    fn take_suffix(&mut self, suffixes: &[&str]) -> bool {
        let found = suffixes.iter().find(|s| self.text.ends_with(**s));
        let Some(suffix) = found.filter(|_| self.syllables > 2) else {
            return false;
        };
        self.text.truncate(self.text.len() - suffix.len());
        self.syllables -= 1;
        true
    }

    fn take_prefix(&mut self, find: fn(&str) -> Option<(Prefix, String)>) -> bool {
        if self.syllables <= 2 {
            return false;
        }
        let Some((prefix, rest)) = find(&self.text) else {
            return false;
        };
        self.text = rest;
        self.syllables -= 1;
        self.prefixes.push(prefix);
        true
    }

    fn take_derivational_suffix(&mut self) -> bool {
        use Prefix::{Ber, Di, Ke, Meng, Pe, Peng, Ter};
        let without = |prefixes: &[Prefix]| !self.prefixes.iter().any(|p| prefixes.contains(p));
        if self.text.ends_with("kan") && without(&[Ke, Peng, Pe]) {
            self.take_suffix(&["kan"])
        } else if self.text.ends_with("an") && without(&[Di, Meng, Ter]) {
            self.take_suffix(&["an"])
        } else if self.text.ends_with('i')
            && !self.text.ends_with("si")
            && without(&[Ber, Ke, Peng])
        {
            self.take_suffix(&["i"])
        } else {
            false
        }
    }
}

fn is_vowel(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u')
}

fn first_prefix(word: &str) -> Option<(Prefix, String)> {
    let before_vowel = |prefix: &str, letter: &str| {
        word.strip_prefix(prefix)
            .filter(|rest| rest.starts_with(is_vowel))
            .map(|rest| format!("{letter}{rest}"))
    };
    if let Some(rest) = word.strip_prefix("meng") {
        return Some((Prefix::Meng, rest.to_owned()));
    }
    if let Some(rest) = before_vowel("meny", "s") {
        return Some((Prefix::Meng, rest));
    }
    if let Some(rest) = ["men", "mem", "me"]
        .iter()
        .find_map(|p| word.strip_prefix(p))
    {
        return Some((Prefix::Meng, rest.to_owned()));
    }
    if let Some(rest) = word.strip_prefix("peng") {
        return Some((Prefix::Peng, rest.to_owned()));
    }
    if let Some(rest) = before_vowel("peny", "s").or_else(|| before_vowel("pen", "t")) {
        return Some((Prefix::Peng, rest));
    }
    [
        ("peny", Prefix::Peng),
        ("pen", Prefix::Peng),
        ("pem", Prefix::Peng),
        ("di", Prefix::Di),
        ("ter", Prefix::Ter),
        ("ke", Prefix::Ke),
    ]
    .iter()
    .find_map(|(text, prefix)| Some((*prefix, word.strip_prefix(text)?.to_owned())))
}

fn second_prefix(word: &str) -> Option<(Prefix, String)> {
    if word == "belajar" || word.starts_with("ber") {
        return Some((Prefix::Ber, word[3..].to_owned()));
    }
    let mut letters = word.strip_prefix("be").unwrap_or_default().chars();
    if letters.next().is_some_and(|c| !is_vowel(c)) && letters.as_str().starts_with("er") {
        return Some((Prefix::Ber, word[2..].to_owned()));
    }
    if word == "pelajar" || word.starts_with("per") {
        return Some((Prefix::Per, word[3..].to_owned()));
    }
    let rest = word.strip_prefix("pe")?;
    Some((Prefix::Pe, rest.to_owned()))
}
