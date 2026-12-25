//! Synonym rules as they are written: `laptop, notebook`, `tv => television`, or as in `WordNet` `s(100000001,1,'fast',a,1,0).`

use super::{
    Phrase,
    rule::{split, unescape},
};
use crate::analysis::{chain::Chain, files, params::Params, refusal::Refusal};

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

/// The lines of the list `synonyms`, and those of the file that `synonyms_path` names when it is given: as OpenSearch reads
/// them, in the place of the list's.
fn lines(params: &Params) -> Result<Vec<String>, Refusal> {
    let owned = |text: &str| files::lines(text).map(str::to_owned).collect::<Vec<_>>();
    if params.list("synonyms").is_some() {
        let rules = params.lines("synonyms").map_err(Refusal::Use)?;
        let rules = rules.into_iter().flatten();
        return Ok(rules.flat_map(|(_, rule)| owned(&rule)).collect());
    }
    // OpenSearch adds `_path` to the name of the setting in the errors of this one.
    let file = params.file("synonyms_path", "synonyms_path_path");
    let file = file.map_err(Refusal::Use)?.ok_or_else(|| {
        Refusal::on_use("synonym requires either `synonyms` or `synonyms_path` to be configured")
    })?;
    let text = String::from_utf8(file).map_err(|_| Refusal::on_use("Failed to build synonyms"))?;
    Ok(owned(&text))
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
            lines: lines(params)?,
            wordnet: format.eq_ignore_ascii_case("wordnet"),
            expand,
            lenient,
        })
    }

    /// Gives `add` each phrase, one that stands for it, and whether the phrase itself stays. `None` when a rule cannot be
    /// read, or `add` takes no more.
    pub fn read(
        &self,
        chain: &Chain,
        mut add: impl FnMut(&Phrase, &Phrase, bool) -> Option<()>,
    ) -> Option<()> {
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
                    self.add_equal(&all, &mut add)?;
                }
                [from, to] => {
                    let (from, to) = (self.phrases(chain, from)?, self.phrases(chain, to)?);
                    for from in &from {
                        for to in &to {
                            Self::add(from, to, false, &mut add)?;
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
        add: &mut impl FnMut(&Phrase, &Phrase, bool) -> Option<()>,
    ) -> Option<()> {
        let mut last = "";
        let mut equal: Vec<Phrase> = Vec::new();
        for line in &self.lines {
            let number = line.get(2..11)?;
            if number != last {
                self.add_equal(&std::mem::take(&mut equal), add)?;
            }
            let start = line.find('\'').map_or(0, |at| at + 1);
            let word = line.get(start..line.rfind('\'')?)?.replace("''", "'");
            equal.push(self.phrase(chain, &word)?);
            last = number;
        }
        self.add_equal(&equal, add)
    }

    fn add_equal(
        &self,
        phrases: &[Phrase],
        add: &mut impl FnMut(&Phrase, &Phrase, bool) -> Option<()>,
    ) -> Option<()> {
        if self.wordnet && phrases.len() < 2 {
            return Some(());
        }
        for (at, from) in phrases.iter().enumerate() {
            if self.expand {
                for (_, to) in phrases.iter().enumerate().filter(|(other, _)| *other != at) {
                    Self::add(from, to, true, add)?;
                }
            } else {
                Self::add(from, &phrases[0], false, add)?;
            }
        }
        Some(())
    }

    fn add(
        from: &Phrase,
        to: &Phrase,
        keeps: bool,
        add: &mut impl FnMut(&Phrase, &Phrase, bool) -> Option<()>,
    ) -> Option<()> {
        // Empty ones are those that a lenient filter left out.
        if from.is_empty() || to.is_empty() {
            return Some(());
        }
        add(from, to, keeps)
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
        let mut tokens = chain.run(text);
        let (steps, _) = tokens.take();
        let fits = !steps.is_empty()
            && tokens.refused.is_none()
            && steps
                .iter()
                .all(|(step, token)| *step == 1 && !token.text.is_empty());
        if fits {
            Some(steps.into_iter().map(|(_, token)| token.text).collect())
        } else {
            self.lenient.then(Phrase::default)
        }
    }
}
