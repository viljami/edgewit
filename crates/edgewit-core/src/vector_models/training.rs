//! A request to train a model.

use serde_json::{Map, Value};

use super::{
    invalid,
    method::{Definition, Tuning, Vectors, level},
};
use crate::{
    analysis::params::text,
    error::IndexError,
    mapping::{ENGINES, FieldType, Method, data_type_named, space_named},
    vector::{DataType, Space},
};

const LONGEST_DESCRIPTION: usize = 1000;

/// The most documents that a page of a search has.
const LARGEST_PAGE: i64 = 10_000;

/// A model as it is asked for, and the vectors that it is trained with.
#[derive(Debug, Clone, PartialEq)]
pub struct Training {
    pub index: String,
    pub field: String,
    /// How many vectors are taken at most.
    pub most: u64,
    pub(super) description: String,
    pub(super) on_disk: Option<bool>,
    pub(super) vectors: Vectors,
    pub(super) definition: Definition,
}

/// The parameters of the body.
const PARAMETERS: [&str; 12] = [
    "training_index",
    "training_field",
    "method",
    "dimension",
    "max_training_vector_count",
    "search_size",
    "description",
    "data_type",
    "mode",
    "compression_level",
    "space_type",
    "engine",
];

/// A body whose parameters are all known.
struct Body<'a>(&'a Map<String, Value>);

impl Body<'_> {
    fn text(&self, name: &str) -> Option<String> {
        let value = self.0.get(name).filter(|value| !value.is_null());
        value.map(text)
    }

    fn number(&self, name: &str) -> Result<Option<i64>, IndexError> {
        let Some(value) = self.0.get(name) else {
            return Ok(None);
        };
        let text = text(value);
        let number = text.parse::<i32>().map_err(|_| {
            IndexError::illegal_argument(format!(
                "Value [{text}] of [{name}] is not a whole number that an integer holds"
            ))
        })?;
        Ok(Some(number.into()).filter(|number| *number != -1))
    }

    fn needed<T>(name: &str, value: Option<T>) -> Result<T, IndexError> {
        value.ok_or_else(|| IndexError::illegal_argument(format!("Request did not set \"{name}.")))
    }
}

impl Training {
    /// Reads the body of a request.
    ///
    /// # Errors
    ///
    /// OpenSearch's for what cannot be read, is missing or contradicts itself. What does not fit the index or the method is
    /// told by [`Self::wrong`].
    pub fn read(body: &Value) -> Result<Self, IndexError> {
        let refused = |why: String| IndexError::illegal_argument(why);
        let Some(fields) = body.as_object() else {
            return Err(IndexError::parse("the body is not an object"));
        };
        if let Some(name) = fields
            .keys()
            .find(|name| !PARAMETERS.contains(&name.as_str()))
        {
            return Err(refused(format!(
                "Unable to parse token. \"{name}\" is not a valid parameter."
            )));
        }
        let body = Body(fields);
        let method = body.0.get("method").map(method).transpose()?;
        let dimension = body.number("dimension")?;
        let most = body.number("max_training_vector_count")?;
        let page = body.number("search_size")?;
        let description = body.text("description").unwrap_or_default();
        if description.contains(',') {
            return Err(refused(
                "Model description cannot contain any commas: ','".into(),
            ));
        }
        let data_type = body.text("data_type");
        let data_type = data_type.map_or(Ok(DataType::Float), |name| data_type_named(&name))?;
        let (mode, asked) = (body.text("mode"), body.text("compression_level"));
        let named = body
            .text("space_type")
            .filter(|name| !name.is_empty() && name != "undefined");
        let named = named.map(|name| space_named(&name)).transpose()?;
        if method.is_none() && mode.is_none() && asked.is_none() {
            return Err(refused(
                "At least \"[method]\", \"[mode]\" or \"[compression_level]\" needs to be set"
                    .into(),
            ));
        }
        let dimension = Body::needed("dimension", dimension)?;
        let index = Body::needed("training_index", body.text("training_index"))?;
        let field = Body::needed("training_field", body.text("training_field"))?;
        if (mode.is_some() || asked.is_some()) && data_type != DataType::Float {
            return Err(refused(
                "When \"[mode]\" or \"[compression_level]\" is set, \"[data_type]\" must be set to \"[float]\"".into(),
            ));
        }
        let space = space(method.as_ref(), named, data_type)?;
        check_engine(method.as_ref(), body.text("engine").as_deref())?;
        let on_disk = mode.as_deref().map(on_disk).transpose()?.flatten();
        let level = asked.as_deref().map(level).transpose()?.flatten();
        let vectors = Vectors {
            dimension: usize::try_from(dimension).unwrap_or_default(),
            data_type,
            space,
        };
        let tuned = Tuning {
            level,
            on_disk: on_disk == Some(true),
        };
        let definition = Definition::complete(method.as_ref(), vectors, tuned)?;
        if let Some(most) = most.filter(|most| *most < 1) {
            return Err(refused(format!(
                "Maximum vector count {most} is invalid. Maximum vector count must be greater than 0"
            )));
        }
        if let Some(page) = page.filter(|page| !(1..=LARGEST_PAGE).contains(page)) {
            return Err(refused(format!(
                "Search size {page} is invalid. Search size must be between 0 and 10,000"
            )));
        }
        let most = most.and_then(|most| u64::try_from(most).ok());
        Ok(Self {
            index,
            field,
            most: most.unwrap_or(u64::MAX),
            description,
            on_disk,
            vectors,
            definition,
        })
    }

    /// What is wrong with it, all of it, when `field` is the one it names and `is_there` says whether its index is;
    /// `preferred` is a node that it names and that is not there.
    #[must_use]
    pub fn wrong(
        &self,
        preferred: Option<&str>,
        is_there: bool,
        field: Option<&FieldType>,
    ) -> Vec<String> {
        let mut wrong = self.definition.wrong(self.vectors);
        wrong.extend(preferred.map(|node| format!("Preferred node \"{node}\" does not exist")));
        if self.description.chars().count() > LONGEST_DESCRIPTION {
            wrong.push(format!(
                "Description exceeds limit of {LONGEST_DESCRIPTION} characters"
            ));
        }
        if is_there {
            wrong.extend(self.misfit(field));
        } else {
            wrong.push(format!("Index \"{}\" does not exist.", self.index));
        }
        wrong
    }

    /// Why the vectors of `field` are not those of the model.
    fn misfit(&self, field: Option<&FieldType>) -> Option<String> {
        let name = &self.field;
        let field = match field {
            None => return Some(format!("Field \"{name}\" does not exist.")),
            Some(FieldType::Knn(field)) => field,
            Some(_) => return Some(format!("Field \"{name}\" is not of type knn_vector.")),
        };
        if let Err(waits) = field.ready() {
            return Some(waits.reason);
        }
        let Vectors {
            dimension,
            data_type,
            ..
        } = self.vectors;
        if field.data_type() != data_type {
            return Some(format!(
                "Field \"{name}\" has data type {}, which is different from data type used in the training request: {}",
                field.data_type().name(),
                data_type.name()
            ));
        }
        if self.definition.packs() && data_type != DataType::Float {
            return Some(format!(
                "encoder is not supported for vector data type [{}]",
                data_type.name()
            ));
        }
        (field.dimension() != dimension).then(|| {
            format!(
                "Field \"{name}\" has dimension {}, which is different from dimension specified in the training request: \
                 {dimension}",
                field.dimension()
            )
        })
    }

    /// Checks that `count` vectors are enough to begin with.
    ///
    /// # Errors
    ///
    /// OpenSearch's.
    pub fn check_count(&self, count: u64) -> Result<(), IndexError> {
        let least = self.definition.least();
        if count.min(self.most) < least {
            return Err(invalid(format!(
                "Number of training points should be greater than {least}"
            )));
        }
        Ok(())
    }

    /// Why `count` vectors make no model.
    #[must_use]
    pub fn failure(&self, count: u64) -> Option<String> {
        let (count, clusters) = (count.min(self.most), self.definition.clusters());
        (count < clusters).then(|| {
            format!(
                "Failed to execute training. Number of training points ({count}) should be at least as large as number of \
                 clusters ({clusters})"
            )
        })
    }
}

/// Reads the `method`, whose engine is checked with the rest of the request.
fn method(given: &Value) -> Result<Method, IndexError> {
    let engine = given["engine"].as_str();
    if engine.is_some_and(|engine| engine != "faiss" && ENGINES.contains(&engine)) {
        return Err(untrained(engine.unwrap_or_default()));
    }
    Method::parse(given)
}

fn check_engine(method: Option<&Method>, own: Option<&str>) -> Result<(), IndexError> {
    let Some(own) = own.filter(|own| !own.is_empty() && *own != "undefined") else {
        return Ok(());
    };
    if !ENGINES.contains(&own) {
        return Err(IndexError::illegal_argument(format!(
            "Invalid engine type: {own}"
        )));
    }
    let of_method = method.and_then(|method| method.engine.as_deref());
    if of_method.is_some_and(|engine| engine != own) {
        return Err(invalid(format!(
            "Cannot specify conflicting engines: [{}] and [{own}]",
            of_method.unwrap_or_default()
        )));
    }
    if own == "faiss" {
        Ok(())
    } else {
        Err(untrained(own))
    }
}

fn untrained(engine: &str) -> IndexError {
    invalid(format!(
        "Cannot use \"{engine}\" engine from training context"
    ))
}

/// The space of the method, or the request's `own`.
fn space(
    method: Option<&Method>,
    own: Option<Space>,
    data_type: DataType,
) -> Result<Space, IndexError> {
    let of_method = method.and_then(|method| method.space);
    match (of_method, own) {
        (Some(one), Some(other)) if one != other => Err(IndexError::mapper_parsing(format!(
            "Cannot specify conflicting space types: \"[{}]\" \"[{}]\"",
            one.name(),
            other.name()
        ))),
        (space, own) => Ok(space
            .or(own)
            .unwrap_or_else(|| Space::default_of(data_type))),
    }
}

/// Whether the mode `name` keeps vectors on disk; `None` for an empty name.
fn on_disk(name: &str) -> Result<Option<bool>, IndexError> {
    match name.to_ascii_lowercase().as_str() {
        "" => Ok(None),
        "in_memory" => Ok(Some(false)),
        "on_disk" => Ok(Some(true)),
        _ => Err(IndexError::illegal_argument(format!(
            "Invalid mode: \"[{name}]\""
        ))),
    }
}

#[cfg(test)]
mod tests;
