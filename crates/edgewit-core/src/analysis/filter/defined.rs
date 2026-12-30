//! A token filter as an index or a request defines it: most are filters by themselves, but `synonym`, `synonym_graph` and
//! `multiplexer` depend on what is before them in an analyzer (OpenSearch's `getChainAwareTokenFilterFactory`).

use super::{Filter, condition::Condition, predicate::Predicate, synonyms::Unread};
use crate::{
    analysis::{
        chain::{Chain, Component},
        differences::Differences,
        params::Params,
        refusal::Refusal,
        registry::Analyzers,
    },
    error::IndexError,
};

/// How many filters one may have in it, and how deep in each other. Each name of a filter that has others brings all of them,
/// so that a few definitions can stand for more filters than fit in memory.
const MOST: usize = 1000;
const DEEPEST: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Defined {
    Ready(Filter),
    Synonyms(Unread),
    Multiplexer {
        /// Names of filters, several with commas between them.
        filters: Vec<String>,
        /// Whether the words stay too.
        original: bool,
    },
    Condition {
        predicate: Predicate,
        /// Names of filters.
        filters: Vec<String>,
    },
}

impl Defined {
    /// The filter that OpenSearch has as `name` without a definition; `None` when it has none.
    ///
    /// # Errors
    ///
    /// Those of [`Filter::named`].
    pub fn named(name: &str) -> Result<Option<Self>, Refusal> {
        if name == "multiplexer" {
            return Self::define(name, name, &Params::default(), &Differences::default());
        }
        Ok(Filter::named(name)?.map(Self::Ready))
    }

    /// Whether `name` is a filter that OpenSearch has only with settings of its own.
    #[must_use]
    pub fn needs_settings(name: &str) -> bool {
        Filter::needs_settings(name)
    }

    /// The filter that `params` define as `name`, of the type `kind`; `None` for a type that does not exist.
    ///
    /// # Errors
    ///
    /// Those of [`Filter::define`].
    pub fn define(
        name: &str,
        kind: &str,
        params: &Params,
        differences: &Differences,
    ) -> Result<Option<Self>, Refusal> {
        Ok(Some(match kind {
            "synonym" | "synonym_graph" => Self::Synonyms(Unread::define(
                params,
                kind == "synonym_graph",
                differences.synonyms(),
            )?),
            "multiplexer" => Self::Multiplexer {
                filters: params.list("filters").unwrap_or_default(),
                original: params.flag("preserve_original", true)?,
            },
            "condition" => {
                let predicate = Predicate::define(name, params)?;
                let filters = params.list("filter").unwrap_or_default();
                if filters.is_empty() {
                    return Err(IndexError::illegal_argument(format!(
                        "Empty list of filters provided to tokenfilter [{name}]"
                    ))
                    .into());
                }
                Self::Condition { predicate, filters }
            }
            _ => return Ok(Filter::define(name, kind, params, differences)?.map(Self::Ready)),
        }))
    }

    /// The filter after those of `chain`, which has it as `name`. It may read synonyms with an analyzer that `analyzers`
    /// define when it is not in a multiplexer: `around` are the names of those that it is in.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for synonyms that `chain` cannot read, and for filters that do not exist;
    /// Edgewit's for one that is in itself, and for too many in each other, which end the process of an OpenSearch node.
    pub fn finish(
        self,
        name: &str,
        chain: &Chain,
        analyzers: &Analyzers,
        around: &[&str],
    ) -> Result<Filter, Refusal> {
        match self {
            Self::Ready(filter) => Ok(filter),
            Self::Synonyms(unread) => {
                let reader = unread
                    .analyzer
                    .as_deref()
                    .and_then(|name| analyzers.reader(name, around.is_empty()));
                let synonyms = match reader {
                    Some(reader) => unread.read(reader.chain())?,
                    None => unread.read(&chain.for_synonyms()?)?,
                };
                Ok(Filter::Synonyms(Box::new(synonyms)))
            }
            Self::Multiplexer { filters, original } => {
                let refers =
                    format!("Multiplexing filter [{name}] refers to undefined tokenfilter");
                let mut within = Within::new(name, &refers, (chain, analyzers), around)?;
                let mut chains: Vec<Vec<Filter>> = Vec::new();
                if original {
                    chains.push(Vec::new());
                }
                for names in &filters {
                    let names = names.split(',').map(str::trim);
                    chains.push(within.filters(names.filter(|name| !name.is_empty()))?);
                }
                check_whole(
                    &format!("Multiplexing filter [{name}]"),
                    chains.iter().flatten(),
                )?;
                Ok(Filter::Several(chains))
            }
            Self::Condition { predicate, filters } => {
                let refers = format!(
                    "ScriptedConditionTokenFilter [{name}] refers to undefined token filter"
                );
                let mut within = Within::new(name, &refers, (chain, analyzers), around)?;
                let filters = within.filters(filters.iter().map(String::as_str))?;
                let what = format!("ScriptedConditionTokenFilter [{name}]");
                check_whole(&what, filters.iter())?;
                Ok(Filter::Condition(Box::new(Condition {
                    predicate,
                    filters,
                })))
            }
        }
    }
}

/// Refuses a filter among `filters`, those in `what`, that needs a whole text. OpenSearch takes it, and makes words at no place.
fn check_whole<'a>(
    what: &str,
    mut filters: impl Iterator<Item = &'a Filter>,
) -> Result<(), Refusal> {
    if filters.any(|filter| matches!(filter, Filter::Concatenate(_))) {
        return Err(Refusal::on_use(format!(
            "{what} cannot have a [concatenate_graph] filter"
        )));
    }
    Ok(())
}

/// Makes the filters in the one called `name`.
struct Within<'a> {
    name: &'a str,
    /// What an error for a name of no filter says before it.
    refers: &'a str,
    /// What is before it in the analyzer.
    chain: &'a Chain,
    analyzers: &'a Analyzers,
    /// The names of those that the filters are in, with its own at the end.
    around: Vec<&'a str>,
    count: usize,
}

impl<'a> Within<'a> {
    fn new(
        name: &'a str,
        refers: &'a str,
        (chain, analyzers): (&'a Chain, &'a Analyzers),
        around: &[&'a str],
    ) -> Result<Self, Refusal> {
        let within = [around, &[name]].concat();
        if around.contains(&name) {
            let path = within.join("] -> [");
            return Err(Refusal::on_use(format!(
                "Token filter [{name}] refers to itself: [{path}]"
            )));
        }
        if within.len() > DEEPEST {
            return Err(Refusal::on_use(format!(
                "Token filter [{name}] is in more than [{DEEPEST}] others"
            )));
        }
        Ok(Self {
            name,
            refers,
            chain,
            analyzers,
            around: within,
            count: 0,
        })
    }

    /// The filters with these names, each after the ones before it.
    fn filters<'n>(
        &mut self,
        names: impl Iterator<Item = &'n str>,
    ) -> Result<Vec<Filter>, Refusal> {
        let Self { name, refers, .. } = *self;
        let mut before = self.chain.clone();
        for wanted in names {
            let filter = self
                .analyzers
                .filter(wanted)
                .map_err(Refusal::Use)?
                .ok_or_else(|| Refusal::Missing {
                    name: wanted.to_owned(),
                    why: format!("{refers} [{wanted}]"),
                })?
                .finish(wanted, &before, self.analyzers, &self.around)?;
            self.count += filter.count();
            if self.count > MOST {
                return Err(Refusal::on_use(format!(
                    "Token filter [{name}] has more than [{MOST}] filters in it"
                )));
            }
            before.filters.push(Component::new(wanted, filter));
        }
        let own = before.filters.split_off(self.chain.filters.len());
        Ok(own.into_iter().map(|filter| filter.part).collect())
    }
}
