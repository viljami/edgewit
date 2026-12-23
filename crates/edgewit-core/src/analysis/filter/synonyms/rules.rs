//! Synonym rules as they are written: `laptop, notebook`, `tv => television`, or as in `WordNet` `s(100000001,1,'fast',a,1,0).`

use super::Phrase;
use crate::analysis::{chain::Chain, params::Params, refusal::Refusal};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rules {
    lines: Vec<String>,
    /// Whether they are written as those of `WordNet`.
    wordnet: bool,
    /// Whether the words of a rule without `=>` all stand for each other. Otherwise the first stands for them all.
    expand: bool,
    /// Whether a rule that cannot be read is left out.
    lenient: bool,
}

impl Rules {
    /// The rules that `params` give.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a flag that is none, and without rules.
    pub fn define(params: &Params) -> Result<Self, Refusal> {
        let format = params.string("format").unwrap_or_default();
        let (expand, lenient) = (params.flag("expand", true)?, params.flag("lenient", false)?);
        Ok(Self {
            lines: params
                .lines("synonyms")
                .ok_or_else(|| {
                    Refusal::on_use(
                        "synonym requires either `synonyms` or `synonyms_path` to be configured",
                    )
                })?
                .into_iter()
                .flat_map(|(_, rule)| rule.lines().map(str::to_owned).collect::<Vec<_>>())
                .collect(),
            wordnet: format.eq_ignore_ascii_case("wordnet"),
            expand,
            lenient,
        })
    }

    /// Gives `add` each phrase, one that stands for it, and whether the phrase itself stays. `None` when a rule cannot be
    /// read.
    pub fn read(&self, chain: &Chain, mut add: impl FnMut(&Phrase, &Phrase, bool)) -> Option<()> {
        if self.wordnet {
            return self.read_wordnet(chain, &mut add);
        }
        for line in &self.lines {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            match split(line, "=>").as_slice() {
                [] | [_] => {
                    let all = self.phrases(chain, line)?;
                    self.add_equal(&all, &mut add);
                }
                [from, to] => {
                    let (from, to) = (self.phrases(chain, from)?, self.phrases(chain, to)?);
                    for from in &from {
                        for to in &to {
                            Self::add(from, to, false, &mut add);
                        }
                    }
                }
                _ => return None,
            }
        }
        Some(())
    }

    /// Lines with the same number, one after another, are synonyms.
    fn read_wordnet(
        &self,
        chain: &Chain,
        add: &mut impl FnMut(&Phrase, &Phrase, bool),
    ) -> Option<()> {
        let mut last = "";
        let mut equal: Vec<Phrase> = Vec::new();
        for line in &self.lines {
            let number = line.get(2..11)?;
            if number != last {
                self.add_equal(&std::mem::take(&mut equal), add);
            }
            let start = line.find('\'').map_or(0, |at| at + 1);
            let word = line.get(start..line.rfind('\'')?)?.replace("''", "'");
            equal.push(self.phrase(chain, &word)?);
            last = number;
        }
        self.add_equal(&equal, add);
        Some(())
    }

    fn add_equal(&self, phrases: &[Phrase], add: &mut impl FnMut(&Phrase, &Phrase, bool)) {
        if self.wordnet && phrases.len() < 2 {
            return;
        }
        for (at, from) in phrases.iter().enumerate() {
            if self.expand {
                for (_, to) in phrases.iter().enumerate().filter(|(other, _)| *other != at) {
                    Self::add(from, to, true, add);
                }
            } else {
                Self::add(from, &phrases[0], false, add);
            }
        }
    }

    fn add(from: &Phrase, to: &Phrase, keeps: bool, add: &mut impl FnMut(&Phrase, &Phrase, bool)) {
        // Empty ones are those that a lenient filter left out.
        if !from.is_empty() && !to.is_empty() {
            add(from, to, keeps);
        }
    }

    /// The phrases between the commas of `text`.
    fn phrases(&self, chain: &Chain, text: &str) -> Option<Vec<Phrase>> {
        split(text, ",")
            .iter()
            .map(|phrase| self.phrase(chain, unescape(phrase).trim_matches(|c| c <= ' ')))
            .collect()
    }

    /// The words of `text`, which must follow each other; none when they do not and that is no reason to fail.
    fn phrase(&self, chain: &Chain, text: &str) -> Option<Phrase> {
        let (steps, _) = chain.run(text).take();
        let fits = !steps.is_empty()
            && steps
                .iter()
                .all(|(step, token)| *step == 1 && !token.text.is_empty());
        if fits {
            Some(steps.into_iter().map(|(_, token)| token.text).collect())
        } else {
            self.lenient.then(Phrase::new)
        }
    }
}

/// The parts of `text` between `separator`s that no `\` is before, without the empty ones. A `\` stays.
fn split(text: &str, separator: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix(separator) {
            parts.push(String::new());
            rest = after;
            continue;
        }
        let mut taken = c.len_utf8();
        if c == '\\' {
            taken += rest[taken..].chars().next().map_or(0, char::len_utf8);
        }
        if let Some(part) = parts.last_mut() {
            part.push_str(&rest[..taken]);
        }
        rest = &rest[taken..];
    }
    parts.retain(|part| !part.is_empty());
    parts
}

/// `text` without the `\` before a character.
fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (c, chars.clone().next()) {
            ('\\', Some(next)) => {
                out.push(next);
                chars.next();
            }
            _ => out.push(c),
        }
    }
    out
}
