//! The engine of the stemmers for Galician and Portuguese, after Lucene 10.6's `RSLPStemmerBase`: under the Apache licence 2.0,
//! copyright The Apache Software Foundation.

struct Rule {
    ending: Vec<char>,
    /// How many letters must stand before the ending.
    before: usize,
    replacement: Vec<char>,
    exceptions: Vec<Vec<char>>,
}

/// Rules of which a word follows the first that fits.
pub struct Step {
    /// Whether an exception is a whole word, or else the end of one.
    whole_words: bool,
    rules: Vec<Rule>,
}

impl Step {
    /// Follows the first rule that fits; whether the word has another length now.
    pub fn apply(&self, word: &mut Vec<char>) -> bool {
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

/// The steps in `text`; `galician.txt` tells how they are written.
pub fn steps(text: &str) -> Vec<Step> {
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

/// `word` after the first of `steps` only, which is the plural.
pub fn first_step(steps: &[Step], word: &str) -> String {
    let mut word: Vec<char> = word.chars().collect();
    if let Some(step) = steps.first() {
        step.apply(&mut word);
    }
    word.into_iter().collect()
}
