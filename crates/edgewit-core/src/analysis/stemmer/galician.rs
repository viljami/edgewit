//! Galician, after Lucene 10.6: under the Apache licence 2.0, copyright The Apache Software Foundation. The rules are in
//! `galician.txt`.

use std::sync::LazyLock;

struct Rule {
    ending: Vec<char>,
    /// How many letters must stand before the ending.
    before: usize,
    replacement: Vec<char>,
    exceptions: Vec<Vec<char>>,
}

struct Step {
    /// Whether an exception is a whole word, or else the end of one.
    whole_words: bool,
    rules: Vec<Rule>,
}

/// Plural, unification, adverb, augmentative, noun, verb and vowel.
static STEPS: LazyLock<Vec<Step>> = LazyLock::new(|| steps(include_str!("galician.txt")));

pub fn stem(word: &str) -> String {
    let mut word: Vec<char> = word.chars().collect();
    if let [plural, unification, adverb, augmentative, noun, verb, vowel] = STEPS.as_slice() {
        plural.apply(&mut word);
        unification.apply(&mut word);
        adverb.apply(&mut word);
        while augmentative.apply(&mut word) {}
        if !noun.apply(&mut word) {
            verb.apply(&mut word);
        }
        vowel.apply(&mut word);
    }
    word.into_iter().map(without_accent).collect()
}

impl Step {
    /// Follows the first rule that fits; whether the word has another length now.
    fn apply(&self, word: &mut Vec<char>) -> bool {
        let length = word.len();
        if let Some(rule) = self.rules.iter().find(|rule| self.fits(rule, word)) {
            word.truncate(length - rule.ending.len());
            word.extend(&rule.replacement);
        }
        word.len() != length
    }

    fn fits(&self, rule: &Rule, word: &[char]) -> bool {
        word.len() >= rule.before + rule.ending.len()
            && word.ends_with(&rule.ending)
            && !rule.exceptions.iter().any(|exception| {
                if self.whole_words {
                    word == exception
                } else {
                    word.ends_with(exception)
                }
            })
    }
}

fn steps(text: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        if line.starts_with('[') {
            steps.push(Step {
                whole_words: line.ends_with("words"),
                rules: Vec::new(),
            });
        } else if let (Some(step), Some(rule)) = (steps.last_mut(), rule(line)) {
            step.rules.push(rule);
        }
    }
    steps
}

fn rule(line: &str) -> Option<Rule> {
    let mut parts = line.split(' ');
    Some(Rule {
        ending: parts.next()?.chars().collect(),
        before: parts.next()?.parse().ok()?,
        replacement: parts
            .next()
            .filter(|text| *text != "-")
            .unwrap_or_default()
            .chars()
            .collect(),
        exceptions: parts.map(|word| word.chars().collect()).collect(),
    })
}

fn without_accent(c: char) -> char {
    match c {
        'á' => 'a',
        'é' | 'ê' => 'e',
        'í' => 'i',
        'ó' => 'o',
        'ú' => 'u',
        _ => c,
    }
}
