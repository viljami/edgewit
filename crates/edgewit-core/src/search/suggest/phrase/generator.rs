//! `direct_generator`: a field whose words may stand in a text for the ones that are there.

use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
    search::suggest::{
        distance::Distance,
        options,
        spelling::{Mode, Order, Spelling},
    },
};

/// OpenSearch's name for the parser of a generator.
const PARSER: &str = "direct_generator";

/// One generator, as the request has it. OpenSearch checks its names on the shard.
#[derive(Debug, Clone, PartialEq)]
pub struct Generator {
    pub field: String,
    pub size: usize,
    /// The analyzer a word goes through before others are looked for.
    pub pre_filter: Option<String>,
    /// The analyzer the words found go through.
    pub post_filter: Option<String>,
    mode: Option<String>,
    order: Option<String>,
    distance: Option<String>,
    spelling: Spelling,
}

impl Generator {
    /// The generator of a suggester that names none.
    pub fn of_field(field: &str) -> Self {
        Self {
            field: field.to_owned(),
            size: 5,
            pre_filter: None,
            post_filter: None,
            mode: None,
            order: None,
            distance: None,
            spelling: Spelling::default(),
        }
    }

    /// Parses `node`, an object.
    ///
    /// # Errors
    ///
    /// OpenSearch's `x_content_parse_exception` for an option it does not have and a value out of range, and its
    /// `illegal_argument_exception` when there is no `field`.
    pub fn parse(node: &Node) -> Result<Self, IndexError> {
        let mut generator = Self::of_field("");
        let mut named = false;
        for field in node.fields().unwrap_or_default() {
            generator.read(field)?;
            named |= field.name == "field";
        }
        if !named {
            return Err(IndexError::illegal_argument("Required [field]"));
        }
        Ok(generator)
    }

    fn read(&mut self, field: &Field) -> Result<(), IndexError> {
        let spelling = &mut self.spelling;
        match field.name.as_str() {
            "field" => self.field = word(field)?,
            "pre_filter" => self.pre_filter = Some(word(field)?),
            "post_filter" => self.post_filter = Some(word(field)?),
            "suggest_mode" => self.mode = Some(word(field)?),
            "sort" => self.order = Some(word(field)?),
            "string_distance" => self.distance = Some(word(field)?),
            "min_doc_freq" => spelling.min_doc_freq = number(field, options::float)?,
            "max_term_freq" => spelling.max_term_freq = number(field, options::float)?,
            "accuracy" => spelling.accuracy = number(field, options::float)?,
            "max_inspections" => spelling.max_inspections = whole(field)?,
            "min_word_length" => spelling.min_word_length = whole(field)?,
            "prefix_length" => spelling.prefix_length = whole(field)?,
            "size" => {
                self.size = whole(field)?;
                if self.size == 0 {
                    return Err(refused(field, "Size must be positive".to_owned()));
                }
            }
            "max_edits" => {
                let edits = number(field, options::whole)?;
                spelling.max_edits = match edits {
                    1 => 1,
                    2 => 2,
                    _ => return Err(refused(field, format!("Illegal max_edits value {edits}"))),
                };
            }
            name => {
                let what = format!("unknown field [{name}]");
                return Err(IndexError::x_content(field.pos, PARSER, &what, None));
            }
        }
        Ok(())
    }

    /// How words must be spelled that this gives.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a `suggest_mode`, `sort` or `string_distance` it does not have,
    /// and for a fraction of a number of documents.
    pub fn spelling(&self) -> Result<Spelling, IndexError> {
        let mut spelling = self.spelling.clone();
        if let Some(mode) = &self.mode {
            let mode = mode.to_lowercase();
            spelling.mode = match mode.as_str() {
                "missing" => Mode::Missing,
                "popular" => Mode::Popular,
                "always" => Mode::Always,
                _ => {
                    let reason = format!("Illegal suggest mode {mode}");
                    return Err(IndexError::illegal_argument(reason));
                }
            };
        }
        if let Some(order) = &self.order {
            spelling.order = Order::parse(order)?;
        }
        if let Some(distance) = &self.distance {
            spelling.distance = Distance::parse(distance, &distance.to_lowercase())?;
        }
        let split = |documents: f32| documents >= 1.0 && documents.fract() != 0.0;
        if split(spelling.max_term_freq) || split(spelling.min_doc_freq) {
            return Err(IndexError::illegal_argument(
                "Fractional absolute document frequencies are not allowed",
            ));
        }
        Ok(spelling)
    }
}

fn word(field: &Field) -> Result<String, IndexError> {
    match &field.value.kind {
        Kind::String(text) => Ok(text.clone()),
        _ => Err(other_kind(field)),
    }
}

fn number<T>(
    field: &Field,
    read: impl FnOnce(&Field) -> Result<T, IndexError>,
) -> Result<T, IndexError> {
    if !matches!(field.value.kind, Kind::Number(_) | Kind::String(_)) {
        return Err(other_kind(field));
    }
    read(field).map_err(|cause| failed(field, cause))
}

/// A whole number, or 0 for one below it.
fn whole(field: &Field) -> Result<usize, IndexError> {
    let number = number(field, options::whole)?;
    Ok(usize::try_from(number).unwrap_or(0))
}

fn other_kind(field: &Field) -> IndexError {
    let (name, token) = (&field.name, field.value.token());
    let what = format!("{name} doesn't support values of type: {token}");
    IndexError::x_content(field.value.pos, PARSER, &what, None)
}

fn refused(field: &Field, reason: String) -> IndexError {
    failed(field, IndexError::illegal_argument(reason))
}

fn failed(field: &Field, cause: IndexError) -> IndexError {
    let what = format!("failed to parse field [{}]", field.name);
    IndexError::x_content(field.value.pos, PARSER, &what, Some(cause))
}
