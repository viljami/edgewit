//! `scripted`: a script in Painless weighs the words (ADR 0494), OpenSearch's `ScriptedSimilarity`.

use std::{
    fmt::{self, Write as _},
    time::Instant,
};

use edgewit_painless::{
    classes::facts::{DOC, FIELD, QUERY, TERM},
    value::{Object, Value},
};
use tantivy::query::Explanation;

use super::{
    Held, Length,
    explain::{of, whole},
    statistics::{Counts, Texts, single},
};
use crate::{
    error::IndexError,
    painless::{Compiled, Definition, For},
    search::{
        bm25::{byte4_to_int, int_to_byte4},
        describe::java_float,
    },
    stop,
};

/// The scripts of a similarity: one weighs a word in a text, and another may compute the part that is the same for all texts.
#[derive(Clone)]
pub struct Scripted {
    score: Compiled,
    weight: Option<Compiled>,
}

impl fmt::Debug for Scripted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.shown())
    }
}

/// The scripts are what their texts say.
impl PartialEq for Scripted {
    fn eq(&self, other: &Self) -> bool {
        self.shown() == other.shown()
    }
}

/// The number that `script` gives.
fn number(script: &Compiled, given: Vec<Value>) -> Result<f64, IndexError> {
    let value = script.run(given, Instant::now())?;
    Ok(value.as_double().unwrap_or(f64::NAN))
}

/// A word in a text, as a script sees it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Seen {
    pub counts: Counts,
    pub boost: f32,
    /// What the script for the weight gave, or 1.
    pub weight: f64,
    pub freq: f32,
    pub length: u32,
}

impl Scripted {
    /// The similarity of these scripts.
    ///
    /// # Errors
    ///
    /// Those of [`Definition::ready`]; what the scripts throw for numbers that OpenSearch tries them with; and its
    /// `illegal_argument_exception` for scores below 0, those that fall when a word is there more often, and those that rise
    /// with the length of the text.
    pub(super) fn new(score: Definition, weight: Option<Definition>) -> Result<Self, IndexError> {
        let scripted = Self {
            score: Compiled::new(score, For::Similarity)?,
            weight: weight
                .map(|weight| Compiled::new(weight, For::SimilarityWeight))
                .transpose()?,
        };
        scripted.check()?;
        Ok(scripted)
    }

    fn check(&self) -> Result<(), IndexError> {
        let counts = Counts {
            all: Texts {
                documents: 1100,
                words: 3000,
                different: 2000,
                length: Length::Places,
            },
            word: Held {
                documents: 100,
                occurrences: 130,
            },
        };
        let boost = 2.0;
        let weight = self.weight(counts, boost)?;
        let seen = |freq: u8, length: i64| Seen {
            counts,
            boost,
            weight,
            freq: freq.into(),
            length: byte4_to_int(int_to_byte4(length)),
        };
        let refused = |why: &str, wrong: &[(Seen, f32)]| {
            let shown = wrong.iter().map(|(seen, score)| {
                let freq = format!("{}", seen.freq);
                self.told(seen, *score, &freq)
            });
            let shown: Vec<String> = shown.collect();
            Err(IndexError::illegal_argument(format!(
                "{why}:\n{}",
                shown.join("\n")
            )))
        };
        let often = (1..=10).map(|freq| self.tried(seen(freq, 20)));
        let often = often.collect::<Result<Vec<_>, _>>()?;
        if let Some(wrong) = often.iter().find(|(_, score)| *score < 0.0) {
            let why = "Similarities should not return negative scores";
            return refused(why, std::slice::from_ref(wrong));
        }
        let falls = |pair: &&[(Seen, f32)]| matches!(pair, [(_, less), (_, more)] if more < less);
        if let Some(wrong) = often.windows(2).find(falls) {
            let why = "Similarity scores should not decrease when term frequency increases";
            return refused(why, wrong);
        }
        let long = (1..=10).map(|length| self.tried(seen(1, length)));
        let long = long.collect::<Result<Vec<_>, _>>()?;
        let rises = |pair: &&[(Seen, f32)]| matches!(pair, [(_, short), (_, long)] if long > short);
        if let Some(wrong) = long.windows(2).find(rises) {
            let why = "Similarity scores should not increase when norm increases";
            return refused(why, wrong);
        }
        Ok(())
    }

    fn tried(&self, seen: Seen) -> Result<(Seen, f32), IndexError> {
        Ok((seen, self.score(&seen)?))
    }

    /// What the script for the weight gives for a word, and 1 without one.
    pub(super) fn weight(&self, counts: Counts, boost: f32) -> Result<f64, IndexError> {
        match &self.weight {
            Some(script) => number(script, facts(counts, boost)),
            None => Ok(1.0),
        }
    }

    /// The score of a clause in a text: that of its word, or the sum of its words.
    ///
    /// # Errors
    ///
    /// What the script throws, and `illegal_argument_exception` for a score below 0.
    pub(super) fn together(&self, seen: &[Seen]) -> Result<f32, IndexError> {
        // Nobody takes the text any more, but the search may still go through the others.
        if stop::late() {
            return Ok(0.0);
        }
        let each = seen.iter().map(|seen| self.score(seen));
        let each = each.collect::<Result<Vec<_>, _>>()?;
        let score = sum(&each);
        // A script may be slow.
        let _ = stop::now();
        if score < 0.0 {
            let told = self.told_together(seen, &each);
            return Err(IndexError::illegal_argument(format!(
                "Similarities must not produce negative scores, but got:\n{told}"
            )));
        }
        Ok(score)
    }

    /// The score of a word in a text, which may be below 0.
    pub(super) fn score(&self, seen: &Seen) -> Result<f32, IndexError> {
        let doc = vec![
            Value::Int(seen.length.try_into().unwrap_or(i32::MAX)),
            Value::Float(seen.freq),
        ];
        let mut given = vec![Value::Double(seen.weight)];
        given.extend(facts(seen.counts, seen.boost));
        given.push(Value::object(Object::Facts(DOC, doc)));
        number(&self.score, given).map(single)
    }

    /// How the script came to the score of a clause.
    pub(super) fn explain_together(&self, seen: &[Seen]) -> Result<Explanation, IndexError> {
        let each = seen.iter().map(|seen| self.score(seen));
        let each = each.collect::<Result<Vec<_>, _>>()?;
        let mut told = seen
            .iter()
            .zip(&each)
            .map(|(seen, score)| self.explain(seen, *score));
        Ok(match (each.as_slice(), told.next()) {
            ([_], Some(one)) => one,
            (_, first) => of(SUM, sum(&each), first.into_iter().chain(told)),
        })
    }

    /// How the script came to `score`.
    fn explain(&self, seen: &Seen, score: f32) -> Explanation {
        let details = details(seen).map(|(what, detail)| match detail {
            Detail::Float(value) => Explanation::new(what, value),
            Detail::Count(count) => whole(what, count),
        });
        of(self.title(), score, details)
    }

    fn told_together(&self, seen: &[Seen], each: &[f32]) -> String {
        let told = |(seen, score): (&Seen, &f32)| self.told(seen, *score, &java_float(seen.freq));
        let told: Vec<String> = seen.iter().zip(each).map(told).collect();
        if let [one] = told.as_slice() {
            return one.clone();
        }
        let mut all = format!("{} = {SUM}\n", java_float(sum(each)));
        for line in told.iter().flat_map(|told| told.lines()) {
            let _ = writeln!(all, "  {line}");
        }
        all
    }

    /// The explanation as Lucene writes it into an error, with the frequency as `freq`.
    fn told(&self, seen: &Seen, score: f32, freq: &str) -> String {
        let mut told = format!("{} = {}\n", java_float(score), self.title());
        for (what, detail) in details(seen) {
            let shown = match detail {
                _ if what == FREQ => freq.to_owned(),
                Detail::Float(value) => java_float(value),
                Detail::Count(count) => count.to_string(),
            };
            let _ = writeln!(told, "  {shown} = {what}");
        }
        told
    }

    fn title(&self) -> String {
        format!("score from {} computed from:", self.shown())
    }

    fn shown(&self) -> String {
        let weight = self.weight.as_ref();
        let weight = weight.map_or_else(|| "null".to_owned(), Compiled::shown);
        let score = self.score.shown();
        format!("ScriptedSimilarity(weightScript=[{weight}], script=[{score}])")
    }
}

fn details(seen: &Seen) -> [(&'static str, Detail); 9] {
    let (all, word) = (seen.counts.all, seen.counts.word);
    [
        ("weight", Detail::Float(single(seen.weight))),
        ("query.boost", Detail::Float(seen.boost)),
        ("field.docCount", Detail::Count(all.documents)),
        ("field.sumDocFreq", Detail::Count(all.different)),
        ("field.sumTotalTermFreq", Detail::Count(all.words)),
        ("term.docFreq", Detail::Count(word.documents)),
        ("term.totalTermFreq", Detail::Count(word.occurrences)),
        (FREQ, Detail::Float(seen.freq)),
        ("doc.length", Detail::Count(seen.length.into())),
    ]
}

const FREQ: &str = "doc.freq";
const SUM: &str = "Sum of:";

/// As OpenSearch adds the scores of the words of a clause.
fn sum(each: &[f32]) -> f32 {
    match each {
        [one] => *one,
        _ => single(each.iter().copied().map(f64::from).sum()),
    }
}

#[derive(Debug, Clone, Copy)]
enum Detail {
    Float(f32),
    Count(u64),
}

/// `query`, `field` and `term`.
fn facts(counts: Counts, boost: f32) -> Vec<Value> {
    let long = |count: u64| Value::Long(count.try_into().unwrap_or(i64::MAX));
    let Counts { all, word } = counts;
    let field = [all.documents, all.different, all.words];
    let term = [word.documents, word.occurrences];
    let made = |class, facts| Value::object(Object::Facts(class, facts));
    vec![
        made(QUERY, vec![Value::Float(boost)]),
        made(FIELD, field.map(long).to_vec()),
        made(TERM, term.map(long).to_vec()),
    ]
}
