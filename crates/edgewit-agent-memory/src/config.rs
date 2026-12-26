//! How a container works: where its memories are, the models it asks and what it is to learn.

use std::fmt;

use edgewit_ml::{
    Refusal,
    fields::{Fields, flag, list, object, text},
};
use serde_json::{Map, Value, json};

use crate::{
    kind::Kind,
    read::{map, number},
    strategy::{Strategy, merge},
};

/// What the names of the indices begin with, unless a container says otherwise.
const PREFIX: &str = "default";

/// What the names of the indices begin with that belong to the node.
const SYSTEM: &str = ".plugins-ml-am";

/// How many facts are compared with older ones, unless a container says otherwise.
const FACTS: i64 = 5;

/// What a model makes of a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Embedding {
    /// A vector with as many numbers.
    Dense(i64),
    /// Words with weights.
    Sparse,
}

const DENSE: &str = "TEXT_EMBEDDING";
const SPARSE: &str = "SPARSE_ENCODING";

/// What other models are, which make neither.
const OTHERS: [&str; 5] = [
    "REMOTE",
    "SPARSE_TOKENIZE",
    "TEXT_SIMILARITY",
    "QUESTION_ANSWERING",
    "AGENT",
];

impl Embedding {
    /// The kind of the model.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Dense(_) => DENSE,
            Self::Sparse => SPARSE,
        }
    }

    fn dimension(self) -> Option<i64> {
        match self {
            Self::Dense(dimension) => Some(dimension),
            Self::Sparse => None,
        }
    }
}

impl fmt::Display for Embedding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The configuration of a container.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Config {
    /// What the names of its indices begin with.
    pub prefix: String,
    /// The language model.
    pub llm: Option<String>,
    /// The model that finds memories by meaning, and what it makes.
    pub embedding: Option<(String, Embedding)>,
    /// How many facts are compared with older ones, and with how many.
    facts: Option<i64>,
    pub strategies: Vec<Strategy>,
    /// Settings for the indices.
    pub settings: Fields,
    /// How the answers of the language model are read.
    pub parameters: Fields,
    pub no_history: bool,
    pub no_sessions: bool,
    /// Whether the indices belong to the node, which looks after who may read them.
    pub system: bool,
}

/// What a change of a configuration says of the model that finds memories.
struct Asked {
    model: Option<String>,
    kind: Option<&'static str>,
    dimension: Option<i64>,
}

impl Asked {
    fn read(fields: &Fields) -> Result<Self, Refusal> {
        let kind = text(fields, "embedding_model_type")?.map(|name| {
            let mut all = [DENSE, SPARSE].into_iter().chain(OTHERS);
            let found = all.find(|kind| kind.eq_ignore_ascii_case(&name));
            found.ok_or_else(|| Refusal::bad("Wrong function name"))
        });
        let asked = Self {
            model: text(fields, "embedding_model_id")?,
            kind: kind.transpose()?,
            dimension: number(fields, "embedding_dimension")?,
        };
        asked.embedding().map(|_| asked)
    }

    fn embedding(&self) -> Result<Option<(String, Embedding)>, Refusal> {
        let refused = |reason: &str| Err(Refusal::bad(reason));
        let (model, kind) = match (&self.model, self.kind) {
            (None, None) => return Ok(None),
            (Some(_), None) => {
                return refused(
                    "Embedding model type is required when embedding model ID is provided",
                );
            }
            (None, Some(_)) => {
                return refused(
                    "Embedding model ID is required when embedding model type is provided",
                );
            }
            (Some(model), Some(kind)) => (model.clone(), kind),
        };
        let embedding = match (kind, self.dimension) {
            (DENSE, None) => return refused("Dimension is required for TEXT_EMBEDDING"),
            (DENSE, Some(dimension)) => Embedding::Dense(dimension),
            (SPARSE, None) => Embedding::Sparse,
            (SPARSE, Some(_)) => {
                return refused("Dimension is not allowed for SPARSE_ENCODING");
            }
            _ => {
                return refused(
                    "Embedding model type must be either TEXT_EMBEDDING or SPARSE_ENCODING",
                );
            }
        };
        Ok(Some((model, embedding)))
    }
}

impl Config {
    /// The configuration that `value` describes. `random` makes the prefix of indices that are the user's own and have none.
    ///
    /// # Errors
    ///
    /// Something in it cannot be used.
    pub fn read(value: Option<&Value>, random: &dyn Fn() -> String) -> Result<Self, Refusal> {
        let none = Map::new();
        let fields = value.map(|value| object(value, "configuration"));
        let fields = fields.transpose()?.unwrap_or(&none);
        let strategies = list(fields, "strategies")?.unwrap_or_default().iter();
        let strategies = strategies.map(Strategy::read).collect::<Result<_, _>>()?;
        retention(fields)?;
        let embedding = Asked::read(fields)?.embedding()?;
        let system = flag(fields, "use_system_index")?.unwrap_or(true);
        let prefix = text(fields, "index_prefix")?.filter(|prefix| !prefix.trim().is_empty());
        let otherwise = || {
            if system { PREFIX.to_owned() } else { random() }
        };
        let llm = text(fields, "llm_id")?;
        let facts = facts(fields)?.unwrap_or(FACTS);
        Ok(Self {
            prefix: prefix.unwrap_or_else(otherwise),
            facts: llm.as_ref().map(|_| facts),
            llm,
            embedding,
            strategies,
            settings: map(fields, "index_settings")?.unwrap_or_default(),
            parameters: map(fields, "parameters")?.unwrap_or_default(),
            no_history: flag(fields, "disable_history")?.unwrap_or_default(),
            no_sessions: flag(fields, "disable_session")?.unwrap_or_default(),
            system,
        })
    }

    /// The configuration as it is kept and shown.
    #[must_use]
    pub fn show(&self) -> Value {
        let mut shown = Map::new();
        let mut put = |name: &str, value: Value| shown.insert(name.to_owned(), value);
        put("index_prefix", json!(self.prefix));
        if let Some(llm) = &self.llm {
            put("llm_id", json!(llm));
        }
        if let Some((model, embedding)) = &self.embedding {
            put("embedding_model_type", embedding.name().into());
            put("embedding_model_id", json!(model));
            put("embedding_dimension", embedding.dimension().into());
        }
        if let Some(facts) = self.facts {
            put("max_infer_size", facts.into());
        }
        if !self.strategies.is_empty() {
            let strategies = self.strategies.iter().map(Strategy::show).collect();
            put("strategies", strategies);
        }
        if !self.settings.is_empty() {
            put("index_settings", self.settings.clone().into());
        }
        if !self.parameters.is_empty() {
            put("parameters", self.parameters.clone().into());
        }
        put("disable_history", self.no_history.into());
        put("disable_session", self.no_sessions.into());
        put("use_system_index", self.system.into());
        shown.into()
    }

    /// Checks what a container needs for what it is to learn.
    pub(crate) fn check(&self) -> Result<(), Refusal> {
        if self.strategies.is_empty() {
            return Ok(());
        }
        let missing = match (&self.llm, &self.embedding) {
            (Some(_), Some(_)) => return self.strategies.iter().try_for_each(Strategy::check),
            (None, None) => "LLM model and embedding model",
            (None, Some(_)) => "LLM model (llm_id)",
            (Some(_), None) => {
                "embedding model (embedding_model_id, embedding_model_type, dimension)"
            }
        };
        Err(Refusal::bad(format!(
            "Strategies require both an LLM model and embedding model to be configured. Missing: {missing}. Strategies use LLM for fact extraction and embedding model for semantic search."
        )))
    }

    /// Gives the strategies ids, which end in what `random` makes.
    pub(crate) fn complete(&mut self, random: &dyn Fn() -> String) {
        for strategy in &mut self.strategies {
            strategy.complete(&random());
        }
    }

    /// Changes what `value` names of the models and the strategies; the rest of a configuration stays as it was made.
    ///
    /// # Errors
    ///
    /// Something in it cannot be used, or not with what is there.
    pub fn update(&mut self, value: &Value, random: &dyn Fn() -> String) -> Result<(), Refusal> {
        let fields = object(value, "configuration")?;
        retention(fields)?;
        let strategies = list(fields, "strategies")?.unwrap_or_default().iter();
        let strategies = strategies.map(Strategy::read).collect::<Result<_, _>>()?;
        self.change_embedding(&Asked::read(fields)?)?;
        let facts = facts(fields)?;
        if let Some(llm) = text(fields, "llm_id")? {
            self.llm = Some(llm);
            self.facts = self.facts.or(Some(FACTS));
        }
        if self.llm.is_some() {
            self.facts = facts.or(self.facts);
        }
        merge(&mut self.strategies, strategies, random)?;
        self.check()
    }

    fn change_embedding(&mut self, asked: &Asked) -> Result<(), Refusal> {
        if let Some((model, embedding)) = &self.embedding {
            let is_other = asked.model.as_ref().is_some_and(|new| new != model)
                || asked.kind.is_some_and(|new| new != embedding.name())
                || (asked.dimension.is_some() && asked.dimension != embedding.dimension());
            if is_other && !self.strategies.is_empty() {
                let dimension = embedding.dimension().map(|dimension| dimension.to_string());
                return Err(Refusal::bad(format!(
                    "Cannot change embedding configuration once strategies are configured. The long-term memory index already exists with specific embedding mappings. Current: {{embedding_model_id={model}, embedding_model_type={embedding}, dimension={}}}. Create a new memory container if you need different embedding configuration.",
                    dimension.as_deref().unwrap_or("null")
                )));
            }
        }
        if let Some(new) = asked.embedding()? {
            self.embedding = Some(new);
        } else if let (Some((_, Embedding::Dense(dimension))), Some(new)) =
            (&mut self.embedding, asked.dimension)
        {
            *dimension = new;
        }
        Ok(())
    }

    /// The index with the memories of `kind`; `None` if the container keeps none.
    #[must_use]
    pub fn index(&self, kind: Kind) -> Option<String> {
        let learns = self.llm.is_some() && !self.strategies.is_empty();
        let is_kept = match kind {
            Kind::Sessions => !self.no_sessions,
            Kind::Working => true,
            Kind::LongTerm => learns,
            Kind::History => learns && !self.no_history,
        };
        let prefix = &self.prefix;
        is_kept.then(|| {
            if self.system {
                format!("{SYSTEM}-{prefix}-memory-{kind}")
            } else {
                format!("{prefix}-memory-{kind}")
            }
        })
    }

    /// How many facts are compared with older ones, and with how many.
    pub(crate) fn facts(&self) -> usize {
        usize::try_from(self.facts.unwrap_or(FACTS)).unwrap_or_default()
    }
}

fn facts(fields: &Fields) -> Result<Option<i64>, Refusal> {
    let facts = number(fields, "max_infer_size")?;
    if facts.is_some_and(|facts| facts > 10) {
        return Err(Refusal::bad("Maximum infer size cannot exceed 10"));
    }
    Ok(facts)
}

/// Refuses rules about how long memories stay, as OpenSearch does until a cluster turns them on, which Edgewit's cannot.
fn retention(fields: &Fields) -> Result<(), Refusal> {
    let rules = map(fields, "retention_policy")?.unwrap_or_default();
    for (name, rule) in &rules {
        if name == Kind::Working.name() {
            return Err(Refusal::bad(
                "Working memory retention cannot be configured directly. Working memory is deleted when its parent session expires. To control message lifetime, configure retention on \"sessions\" instead.",
            ));
        }
        let kind =
            Kind::find(name).ok_or_else(|| Refusal::bad(format!("unknown memory type: {name}")))?;
        let rule = object(rule, "retention_policy")?;
        for limit in ["retention_days", "max_count"] {
            let is_wrong = number(rule, limit)?.is_some_and(|limit| limit < 1);
            if is_wrong {
                let reason = format!("{limit} must be a positive integer or null");
                return Err(Refusal::bad(reason));
            }
        }
        if kind == Kind::History && number(rule, "retention_days")?.is_some() {
            return Err(Refusal::bad(
                "retention_days is not supported for history memory type",
            ));
        }
    }
    if rules.is_empty() {
        return Ok(());
    }
    Err(no_retention("retention_policy"))
}

/// Why the field `name`, which is about how long memories stay, cannot be set.
pub(crate) fn no_retention(name: &str) -> Refusal {
    Refusal::status(
        403,
        format!(
            "Cannot set {name}: the memory retention feature is not enabled. To enable it, please update the cluster setting plugins.ml_commons.memory.retention_enabled"
        ),
    )
}

#[cfg(test)]
mod tests;
