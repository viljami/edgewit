//! A token filter as an index or a request defines it: most are filters by themselves, but `synonym`, `synonym_graph` and
//! `multiplexer` depend on what is before them in an analyzer (OpenSearch's `getChainAwareTokenFilterFactory`).

use super::{Filter, synonyms::Unread};
use crate::analysis::{
    chain::{Chain, Component},
    differences::Differences,
    params::Params,
    refusal::Refusal,
    registry::Analyzers,
};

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
            _ => return Ok(Filter::define(name, kind, params, differences)?.map(Self::Ready)),
        }))
    }

    /// The filter after those of `chain`, which has it as `name`. It may read synonyms with an analyzer that `analyzers`
    /// define when it is `direct`, not in a multiplexer.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for synonyms that `chain` cannot read, and for filters that do not exist.
    pub fn finish(
        self,
        name: &str,
        chain: &Chain,
        analyzers: &Analyzers,
        direct: bool,
    ) -> Result<Filter, Refusal> {
        match self {
            Self::Ready(filter) => Ok(filter),
            Self::Synonyms(unread) => {
                let reader = unread
                    .analyzer
                    .as_deref()
                    .and_then(|name| analyzers.reader(name, direct));
                let synonyms = match reader {
                    Some(reader) => unread.read(reader.chain())?,
                    None => unread.read(&chain.for_synonyms()?)?,
                };
                Ok(Filter::Synonyms(Box::new(synonyms)))
            }
            Self::Multiplexer { filters, original } => {
                let mut chains: Vec<Vec<Filter>> = Vec::new();
                if original {
                    chains.push(Vec::new());
                }
                for names in &filters {
                    let mut before = chain.clone();
                    let names = names.split(',').map(str::trim);
                    for wanted in names.filter(|name| !name.is_empty()) {
                        let filter = analyzers
                            .filter(wanted)
                            .map_err(Refusal::Use)?
                            .ok_or_else(|| {
                                Refusal::on_use(format!(
                                    "Multiplexing filter [{name}] refers to undefined tokenfilter [{wanted}]"
                                ))
                            })?
                            .finish(wanted, &before, analyzers, false)?;
                        before.filters.push(Component::new(wanted, filter));
                    }
                    let own = before.filters.split_off(chain.filters.len());
                    chains.push(own.into_iter().map(|filter| filter.part).collect());
                }
                let joins = |filter: &Filter| matches!(filter, Filter::Concatenate(_));
                if chains.iter().flatten().any(joins) {
                    return Err(Refusal::on_use(format!(
                        "Multiplexing filter [{name}] cannot have a [concatenate_graph] filter"
                    )));
                }
                Ok(Filter::Several(chains))
            }
        }
    }
}
