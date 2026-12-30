//! How much more often a value is in a bucket than in the background: OpenSearch's significance heuristics.

use crate::{
    aggs::{
        body::{self, flag},
        number_script::NumberScript,
        values::count_f64,
    },
    error::IndexError,
    json_tree::{Field, Kind},
    painless::{Definition, For},
    scripts::Shelf,
};

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Heuristic {
    /// `jlh`: the absolute change of the share times the relative one.
    #[default]
    Jlh,
    MutualInformation(Options),
    ChiSquare(Options),
    /// `gnd`, the Google normalized distance.
    Distance {
        is_superset: bool,
    },
    Percentage,
    Script(Box<Definition>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// `include_negatives`: also values that are rarer in the bucket.
    negatives: bool,
    /// `background_is_superset`: the background has the documents of the bucket too.
    is_superset: bool,
}

/// How many documents a bucket and the background have, and how many of each have the value.
#[derive(Debug, Clone, Copy)]
pub struct Counts {
    pub with: u64,
    pub documents: u64,
    pub background_with: u64,
    pub background: u64,
}

impl Heuristic {
    /// The heuristic that `field` names; `None` when it names none.
    ///
    /// # Errors
    ///
    /// OpenSearch's `x_content_parse_exception` for an unknown or invalid option.
    pub fn parse(field: &Field) -> Result<Option<Self>, IndexError> {
        let name = field.name.as_str();
        let known: &[&str] = match name {
            "jlh" | "percentage" => &[],
            "mutual_information" | "chi_square" => &["include_negatives", "background_is_superset"],
            "gnd" => &["background_is_superset"],
            "script_heuristic" => &["script"],
            _ => return Ok(None),
        };
        let Kind::Object(fields) = &field.value.kind else {
            return Err(IndexError::x_content(
                field.value.pos,
                name,
                &format!("Expected START_OBJECT but was: {}", field.value.token()),
                None,
            ));
        };
        let mut options = Options {
            negatives: false,
            is_superset: true,
        };
        let mut script = None;
        for option in fields {
            if !known.contains(&option.name.as_str()) {
                return Err(body::unknown(name, option));
            }
            match option.name.as_str() {
                "include_negatives" => options.negatives = flag(name, option)?,
                "script" => script = Some(body::script(name, option)?),
                _ => options.is_superset = flag(name, option)?,
            }
        }
        Ok(Some(match name {
            "jlh" => Self::Jlh,
            "mutual_information" => Self::MutualInformation(options),
            "chi_square" => Self::ChiSquare(options),
            "gnd" => Self::Distance {
                is_superset: options.is_superset,
            },
            "percentage" => Self::Percentage,
            _ => {
                let missing = || IndexError::illegal_argument("Required [script]");
                Self::Script(Box::new(script.ok_or_else(missing)?))
            }
        }))
    }

    /// What scores values by it, with the stored `scripts`.
    ///
    /// # Errors
    ///
    /// Those of [`NumberScript::on`].
    pub fn scorer(&self, scripts: &Shelf) -> Result<Scorer<'_>, IndexError> {
        Ok(match self {
            Self::Script(script) => {
                Scorer::Script(NumberScript::on(script, For::Heuristic, scripts)?)
            }
            heuristic => Scorer::Known(heuristic),
        })
    }

    /// The score of a value with `counts`, unless a script gives it.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for counts that cannot be, as when the background leaves out documents of
    /// the bucket.
    fn known(&self, counts: &Counts) -> Result<f64, IndexError> {
        Ok(match self {
            Self::Jlh => {
                counts.check("JLHScore")?;
                jlh(counts)
            }
            Self::Percentage => {
                counts.check("PercentageScore")?;
                if counts.background_with == 0 {
                    return Ok(0.0);
                }
                count_f64(counts.with) / count_f64(counts.background_with)
            }
            Self::MutualInformation(options) => {
                let table = Table::of(counts, options.is_superset, "MutualInformation")?;
                if !options.negatives && table.is_negative() {
                    return Ok(f64::NEG_INFINITY);
                }
                table.mutual_information()
            }
            Self::ChiSquare(options) => {
                let table = Table::of(counts, options.is_superset, "ChiSquare")?;
                if !options.negatives && table.is_negative() {
                    return Ok(f64::NEG_INFINITY);
                }
                table.chi_square()
            }
            Self::Distance { is_superset } => Table::of(counts, *is_superset, "GND")?.distance(),
            Self::Script(_) => f64::NAN,
        })
    }
}

/// A heuristic at work.
#[derive(Debug)]
pub enum Scorer<'a> {
    Known(&'a Heuristic),
    Script(NumberScript),
}

impl Scorer<'_> {
    /// The score of a value with `counts`; only one above 0 is shown.
    ///
    /// # Errors
    ///
    /// Those of [`Heuristic::known`], and what the script throws.
    pub fn score(&self, counts: &Counts) -> Result<f64, IndexError> {
        match self {
            Self::Known(heuristic) => heuristic.known(counts),
            Self::Script(script) => script.score([
                ("_subset_freq", counts.with),
                ("_subset_size", counts.documents),
                ("_superset_freq", counts.background_with),
                ("_superset_size", counts.background),
            ]),
        }
    }
}

fn jlh(counts: &Counts) -> f64 {
    if counts.documents == 0 || counts.background == 0 {
        return 0.0;
    }
    let share = count_f64(counts.with) / count_f64(counts.documents);
    // A value that the background lacks counts as if one document had it.
    let usual = count_f64(counts.background_with.max(1)) / count_f64(counts.background);
    let change = share - usual;
    if change <= 0.0 {
        return 0.0;
    }
    change * (share / usual)
}

impl Counts {
    fn check(&self, by: &str) -> Result<(), IndexError> {
        let refused = |what: &str| Err(IndexError::illegal_argument(format!("{what}, in {by}")));
        if self.with > self.documents {
            return refused("subsetFreq > subsetSize");
        }
        if self.background_with > self.background {
            return refused("supersetFreq > supersetSize");
        }
        Ok(())
    }
}

/// How many documents have the value or not, in the bucket or not.
struct Table {
    neither: f64,
    /// In the bucket, without the value.
    without: f64,
    /// Outside, with the value.
    outside: f64,
    both: f64,
}

impl Table {
    fn of(counts: &Counts, is_superset: bool, by: &str) -> Result<Self, IndexError> {
        counts.check(by)?;
        let Counts {
            with,
            documents,
            background_with,
            background,
        } = *counts;
        if !is_superset {
            return Ok(Self {
                neither: count_f64(background - background_with),
                without: count_f64(documents - with),
                outside: count_f64(background_with),
                both: count_f64(with),
            });
        }
        let what = if with > background_with {
            "subsetFreq > supersetFreq"
        } else if documents > background {
            "subsetSize > supersetSize"
        } else if background_with - with > background - documents {
            "supersetFreq - subsetFreq > supersetSize - subsetSize"
        } else {
            return Ok(Self {
                neither: count_f64((background - documents) - (background_with - with)),
                without: count_f64(documents - with),
                outside: count_f64(background_with - with),
                both: count_f64(with),
            });
        };
        Err(IndexError::illegal_argument(format!(
            "{what}, does your background filter not include all documents in the bucket? If so and it is intentional, \
             set \"background_is_superset\": false"
        )))
    }

    fn all(&self) -> f64 {
        self.neither + self.without + self.outside + self.both
    }

    /// Whether the value is rarer in the bucket than outside.
    fn is_negative(&self) -> bool {
        self.both / (self.both + self.without) < self.outside / (self.outside + self.neither)
    }

    fn mutual_information(&self) -> f64 {
        let all = self.all();
        let (with, without) = (self.outside + self.both, self.neither + self.without);
        let (inside, outside) = (self.without + self.both, self.neither + self.outside);
        let term = |count: f64, row: f64, column: f64| {
            let (numerator, factor) = (all * count, count / all);
            if numerator < 1.0e-7 && factor < 1.0e-7 {
                0.0
            } else {
                factor * (numerator / (row * column)).ln()
            }
        };
        let score = (term(self.neither, without, outside)
            + term(self.without, without, inside)
            + term(self.outside, with, outside)
            + term(self.both, with, inside))
            / 2.0_f64.ln();
        if score.is_nan() {
            f64::NEG_INFINITY
        } else {
            score
        }
    }

    fn chi_square(&self) -> f64 {
        let (with, without) = (self.outside + self.both, self.neither + self.without);
        let (inside, outside) = (self.without + self.both, self.neither + self.outside);
        let apart = self.both * self.neither - self.without * self.outside;
        self.all() * apart.powi(2) / (inside * with * without * outside)
    }

    fn distance(&self) -> f64 {
        let (with, inside) = (self.outside + self.both, self.without + self.both);
        if self.both == 0.0 {
            return 0.0;
        }
        if with.total_cmp(&inside).is_eq() && with.total_cmp(&self.both).is_eq() {
            return 1.0;
        }
        let (with, inside) = (with.ln(), inside.ln());
        let distance = (with.max(inside) - self.both.ln()) / (self.all().ln() - with.min(inside));
        (-distance).exp()
    }
}

#[cfg(test)]
mod tests;
