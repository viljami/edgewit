//! Versions as `major.minor.patch-prerelease+build` (<https://semver.org>), read, shown and ordered as OpenSearch's field
//! type `version` does it.

use crate::error::IndexError;

/// A version number in its parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    numbers: [i32; 3],
    pre: Option<String>,
    build: Option<String>,
}

impl Version {
    /// Reads `text`, in which brackets count for nothing and spaces for dots.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a text that is no version.
    pub fn parse(text: &str) -> Result<Self, IndexError> {
        if text.is_empty() {
            let why = "Version string cannot be null or empty";
            return Err(IndexError::illegal_argument(why));
        }
        let text = text.trim_matches(|letter| letter <= ' ');
        let text = text.replace(['[', ']'], "");
        let text = dotted(&text);
        let Some((numbers, pre, build)) = split(&text) else {
            return Err(IndexError::illegal_argument(format!(
                "Invalid semantic version format: [{text}]"
            )));
        };
        let number = |digits: &str| {
            digits.parse().map_err(|_| {
                IndexError::illegal_argument(format!("Invalid version numbers in: {text}"))
                    .with_caused_by(IndexError::number_format(digits))
            })
        };
        let [major, minor, patch] = numbers;
        Ok(Self {
            numbers: [number(major)?, number(minor)?, number(patch)?],
            pre: pre.map(str::to_owned),
            build: build.map(str::to_owned),
        })
    }

    /// The version as it is written.
    #[must_use]
    pub fn shown(&self) -> String {
        let [major, minor, patch] = self.numbers;
        let part = |mark: &str, part: &Option<String>| {
            part.as_ref()
                .map_or(String::new(), |part| format!("{mark}{part}"))
        };
        let (pre, build) = (part("-", &self.pre), part("+", &self.build));
        format!("{major}.{minor}.{patch}{pre}{build}")
    }

    /// A text that comes before those of later versions. The build does not count, and neither does the case of a
    /// pre-release, whose numbers are compared as words.
    #[must_use]
    pub fn key(&self) -> String {
        let [major, minor, patch] = self.numbers;
        let end = match &self.pre {
            Some(pre) => format!("-{}", pre.to_lowercase()),
            // Comes after `-`.
            None => "~".to_owned(),
        };
        format!("{major:020}.{minor:020}.{patch:020}{end}")
    }
}

/// `text` with a dot in the place of the white space between its words.
fn dotted(text: &str) -> String {
    let is_space = |letter: char| letter.is_ascii_whitespace() || letter == '\u{B}';
    let mut out = String::with_capacity(text.len());
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        if !is_space(letter) {
            out.push(letter);
        } else if letters.peek().is_none_or(|next| !is_space(*next)) {
            out.push('.');
        }
    }
    out
}

type Parts<'a> = ([&'a str; 3], Option<&'a str>, Option<&'a str>);

/// The numbers of `text`, its pre-release and its build; `None` when it is no version.
fn split(text: &str) -> Option<Parts<'_>> {
    let (text, build) = match text.split_once('+') {
        Some((text, build)) => (text, Some(build)),
        None => (text, None),
    };
    let (numbers, pre) = match text.split_once('-') {
        Some((numbers, pre)) => (numbers, Some(pre)),
        None => (text, None),
    };
    let is_word = |word: &str| {
        !word.is_empty() && word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    let is_digits = |word: &str| !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit());
    let is_number = |word: &str| is_digits(word) && (word == "0" || !word.starts_with('0'));
    let is_pre = |word: &str| is_word(word) && (is_number(word) || !is_digits(word));
    let numbers: Vec<&str> = numbers.split('.').collect();
    let fits = numbers.iter().all(|word| is_number(word))
        && pre.is_none_or(|pre| pre.split('.').all(is_pre))
        && build.is_none_or(|build| build.split('.').all(is_word));
    let numbers = <[&str; 3]>::try_from(numbers).ok()?;
    fits.then_some((numbers, pre, build))
}

#[cfg(test)]
mod tests;
