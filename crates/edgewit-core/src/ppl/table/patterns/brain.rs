//! Finds the patterns of log lines, as OpenSearch does with its version of Brain (<https://doi.org/10.1109/TSC.2023.3270566>):
//! what is a number, an address or a time is taken out first; then a word that varies among the lines that have the most
//! words in common becomes `<*>`.

use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

use fancy_regex::{NoExpand, Regex};

use crate::java_hash;

/// What stands for a word that varies.
pub const VARIES: &str = "<*>";

/// The share of the most frequent word's count that words in common need.
pub const SHARE: f32 = 0.3;

/// How many words a place needs to vary, where they are rarer than those in common.
pub const WORDS: usize = 5;

/// Words that vary by their form, in the order that they are taken out.
static FORMS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    [
        (
            r"(/|)([0-9]+\.){3}[0-9]+(:[0-9]+|)(:|)",
            "<*IP*>",
        ),
        (
            r"([0-9]{4}-[0-9]{2}-[0-9]{2})[T ]?([0-9]{2}:[0-9]{2}:[0-9]{2})(\.[0-9]{3})?(Z|([+-][0-9]{2}:?[0-9]{2}))?",
            "<*DATETIME*>",
        ),
        (
            r"\b[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\b",
            "<*UUID*>",
        ),
        (
            r"((0x|0X)[0-9a-fA-F]+)|[a-zA-Z]+[0-9]+|([+-]?[0-9]{4,}(\.[0-9]*)?|\.[0-9]+)",
            VARIES,
        ),
    ]
    .into_iter()
    .filter_map(|(form, name)| Some((Regex::new(form).ok()?, name)))
    .collect()
});

/// How the patterns are looked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    pub share: f32,
    pub words: usize,
    /// The most lines that a pattern keeps.
    pub samples: usize,
    /// How many lines are compared at a time.
    pub at_once: usize,
}

/// A pattern, how many lines have it, and the first of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern<'a> {
    pub text: String,
    pub count: u64,
    pub samples: Vec<&'a str>,
}

/// The words of `line`, with those that vary by their form taken out.
pub fn words(line: &str) -> Vec<String> {
    let mut line = line.to_owned();
    for (form, name) in FORMS.iter() {
        if let std::borrow::Cow::Owned(next) = form.replace_all(&line, NoExpand(name)) {
            line = next;
        }
    }
    let line = numbers_out(&line).replace([',', '+'], " ");
    let line = line.trim_matches(|sign: char| sign <= ' ');
    let mut words = Vec::new();
    for word in line.split(|sign| matches!(sign, ' ' | '\t'..='\r')) {
        if !word.is_empty() || line.is_empty() {
            words.push(word.to_owned());
        }
    }
    words
}

/// `line` without its whole numbers between two signs that are neither letters nor digits; the first is no space.
fn numbers_out(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut kept = 0;
    let mut at = 1;
    while at < bytes.len() {
        // Every byte of a longer sign counts as none of these.
        let before = bytes[at - 1];
        let mut end = at + usize::from(bytes[at] == b'-');
        end += usize::from(bytes.get(end) == Some(&b'+'));
        let digits = bytes[end..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        let after = bytes.get(end + digits);
        let is_number = !before.is_ascii_alphanumeric()
            && before != b' '
            && digits > 0
            && after.is_some_and(|after| !after.is_ascii_alphanumeric());
        if is_number {
            out.push_str(&line[kept..at]);
            out.push_str(VARIES);
            kept = end + digits;
            at = kept;
        }
        at += 1;
    }
    out.push_str(&line[kept..]);
    out
}

/// A word by its number and its place in the line.
type Word = (usize, usize);

/// Lines with as many words, of which as many are as frequent.
type Group = (usize, u64, usize);

/// The patterns of `lines`, the most frequent first.
pub fn patterns<'a>(lines: &[&'a str], options: &Options) -> Vec<Pattern<'a>> {
    let mut found: Vec<Pattern<'a>> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for lines in lines.chunks(options.at_once.max(1)) {
        for pattern in of_part(lines, options) {
            let next = found.len();
            let place = *at.entry(pattern.text.clone()).or_insert(next);
            if place == next {
                found.push(pattern);
                continue;
            }
            let known = &mut found[place];
            known.count += pattern.count;
            let more = options.samples.saturating_sub(known.samples.len());
            known.samples.extend(pattern.samples.into_iter().take(more));
        }
    }
    java_hash::in_map_order(&mut found, |pattern| pattern.text.as_str());
    found.sort_by_key(|pattern| std::cmp::Reverse(pattern.count));
    found
}

/// The patterns of lines that are compared with one another, in the order of OpenSearch's map of them.
fn of_part<'a>(lines: &[&'a str], options: &Options) -> Vec<Pattern<'a>> {
    let mut found: Vec<Pattern<'a>> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for (text, line) in each(lines, options).into_iter().zip(lines) {
        let next = found.len();
        let place = *at.entry(text.clone()).or_insert(next);
        if place == next {
            found.push(Pattern {
                text,
                count: 0,
                samples: Vec::new(),
            });
        }
        let pattern = &mut found[place];
        pattern.count += 1;
        if pattern.samples.len() < options.samples {
            pattern.samples.push(line);
        }
    }
    // Java's `compute` puts a new key before the others of its bucket.
    found.reverse();
    java_hash::in_map_order(&mut found, |pattern| pattern.text.as_str());
    found
}

/// The pattern of each of `lines`, compared with one another.
fn each(lines: &[&str], options: &Options) -> Vec<String> {
    let mut numbers: HashMap<String, usize> = HashMap::new();
    let mut texts: Vec<Vec<usize>> = Vec::with_capacity(lines.len());
    for line in lines {
        let words = words(line).into_iter().map(|word| {
            let next = numbers.len();
            *numbers.entry(word).or_insert(next)
        });
        texts.push(words.collect());
    }
    let mut counts: HashMap<Word, u64> = HashMap::new();
    for word in texts
        .iter()
        .flat_map(|words| words.iter().copied().enumerate())
    {
        *counts.entry(word).or_default() += 1;
    }
    let groups: Vec<Group> = texts
        .iter()
        .map(|words| {
            let (count, same) = common(words, &counts, options.share);
            (words.len(), count, same)
        })
        .collect();
    let mut places: HashMap<(Group, usize), HashSet<usize>> = HashMap::new();
    for (group, words) in groups.iter().zip(&texts) {
        for (place, word) in words.iter().enumerate() {
            places.entry((*group, place)).or_default().insert(*word);
        }
    }
    let mut named = vec![""; numbers.len()];
    for (word, number) in &numbers {
        named[*number] = word;
    }
    let shown = groups.iter().zip(&texts).map(|(group, words)| {
        let words = words.iter().enumerate().map(|(place, word)| {
            let count = counts[&(place, *word)];
            let others = places[&(*group, place)].len();
            let varies = match count.cmp(&group.1) {
                std::cmp::Ordering::Greater => others > 1,
                std::cmp::Ordering::Less => others >= options.words,
                std::cmp::Ordering::Equal => false,
            };
            if varies {
                VARIES.to_owned()
            } else {
                collapsed(named[*word])
            }
        });
        words.collect::<Vec<_>>().join(" ")
    });
    shown.collect()
}

/// How often the words come that `words` has in common with other lines, and how many of its words come so often: the
/// most words, of those that are frequent enough.
fn common(words: &[usize], counts: &HashMap<Word, u64>, share: f32) -> (u64, usize) {
    let mut same: HashMap<u64, usize> = HashMap::new();
    for word in words.iter().copied().enumerate() {
        *same.entry(counts[&word]).or_default() += 1;
    }
    let mut same: Vec<_> = same.into_iter().collect();
    same.sort_by_key(|(count, same)| std::cmp::Reverse((*same, *count)));
    let most = same.iter().map(|(count, _)| *count).max().unwrap_or(0);
    let real = |count: u64| num_traits::AsPrimitive::<f32>::as_(count);
    let least = real(most) * share;
    let enough = same.iter().find(|(count, _)| real(*count) > least);
    enough.or(same.first()).copied().unwrap_or((0, 0))
}

/// `word` with one `<*>` for several in a row.
fn collapsed(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let mut rest = word;
    while let Some(at) = rest.find(VARIES) {
        out.push_str(&rest[..at + VARIES.len()]);
        rest = rest[at..].trim_start_matches(VARIES);
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests;
