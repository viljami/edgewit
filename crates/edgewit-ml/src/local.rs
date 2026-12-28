//! Models that run inside Edgewit (ADR 0342): what a request to register one says, and what is kept of it.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    Refusal,
    fields::{Fields, object, text},
};

/// What such a model does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Function {
    /// It turns a text into a vector.
    #[default]
    TextEmbedding,
    /// It says how well a text answers a question.
    TextSimilarity,
    /// It finds the words that stand for a text.
    SparseEncoding,
    /// It does the same for a question, without a network: the words are those of the question.
    SparseTokenize,
}

impl Function {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::TextEmbedding => "TEXT_EMBEDDING",
            Self::TextSimilarity => "TEXT_SIMILARITY",
            Self::SparseEncoding => "SPARSE_ENCODING",
            Self::SparseTokenize => "SPARSE_TOKENIZE",
        }
    }

    /// The function called `name`, in capitals.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        [
            Self::TextEmbedding,
            Self::TextSimilarity,
            Self::SparseEncoding,
            Self::SparseTokenize,
        ]
        .into_iter()
        .find(|function| function.name() == name)
    }

    /// Whether it finds words.
    #[must_use]
    pub const fn is_sparse(self) -> bool {
        matches!(self, Self::SparseEncoding | Self::SparseTokenize)
    }

    /// Whether a model has to come with a `model_config`.
    pub(crate) const fn needs_config(self) -> bool {
        !self.is_sparse()
    }

    /// Refuses a call that names another `algorithm`. One that names none is for `remote`. The two that find words stand in
    /// for each other.
    ///
    /// # Errors
    ///
    /// It is another one.
    pub fn check(self, algorithm: &str) -> Result<(), Refusal> {
        let named = Self::named(&algorithm.to_uppercase());
        let is_known =
            named.is_some_and(|named| named == self || (named.is_sparse() && self.is_sparse()));
        if is_known || algorithm.eq_ignore_ascii_case("remote") {
            return Ok(());
        }
        Err(Refusal::bad(format!(
            "The model runs [{}], not [{algorithm}]",
            self.name().to_lowercase()
        )))
    }
}

/// How many bytes of a model OpenSearch keeps in one document, by which it counts them.
pub const CHUNK: u64 = 10_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Format {
    TorchScript,
    Onnx,
}

impl Format {
    const fn name(self) -> &'static str {
        match self {
            Self::TorchScript => "torch_script",
            Self::Onnx => "onnx",
        }
    }
}

/// The number `name`.
fn number<T: std::str::FromStr>(fields: &Fields, name: &str) -> Result<Option<T>, Refusal> {
    let written = text(fields, name)?;
    let number = written.map(|text| {
        let number = text.parse();
        number.map_err(|_| Refusal::bad(format!("[{name}] is no number that it can have: {text}")))
    });
    number.transpose()
}

/// The archive that a model is in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Content {
    /// Models that were registered before there were others are of the first one.
    #[serde(default)]
    pub function: Function,
    pub model_format: Format,
    /// The version that a request gives it, which is part of the address of a pretrained model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Where it comes from; without one it is a pretrained model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Its SHA-256. A request may say it; a model that is registered always has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_content_hash_value: Option<String>,
    #[serde(default)]
    pub model_content_size_in_bytes: u64,
    /// How many chunks a client sends it in, when it has no address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_chunks: Option<u32>,
}

impl Content {
    /// The content for `function` that `fields`, a request to register a model, names.
    ///
    /// # Errors
    ///
    /// It has no format or one that is not known, or is a pretrained model without a version.
    pub(crate) fn read(fields: &Fields, function: Function) -> Result<Self, Refusal> {
        let content = Self::described(fields, function)?;
        let is_there = |name: &str| fields.get(name).is_some_and(|value| !value.is_null());
        if content.url.is_some() && !is_there("model_config") && function.needs_config() {
            return Err(Refusal::bad("model config is null"));
        }
        if content.url.is_none() && content.version.is_none() {
            return Err(Refusal::bad(
                "A model without [url] is a pretrained one, which needs its [version]",
            ));
        }
        Ok(content)
    }

    /// The content for `function` that a client is going to send in chunks, as `fields` say.
    ///
    /// # Errors
    ///
    /// It has no format or one that is not known, no hash, no configuration or no number of chunks.
    pub(crate) fn announced(fields: &Fields, function: Function) -> Result<Self, Refusal> {
        let mut content = Self::described(fields, function)?;
        content.url = None;
        if content.model_content_hash_value.is_none() {
            return Err(Refusal::bad("model content hash value is null"));
        }
        let is_there = |name: &str| fields.get(name).is_some_and(|value| !value.is_null());
        if !is_there("model_config") && function.needs_config() {
            return Err(Refusal::bad("model config is null"));
        }
        content.total_chunks = number(fields, "total_chunks")?;
        if content.total_chunks.is_none() {
            return Err(Refusal::bad("total chunks field is null"));
        }
        let size = number(fields, "model_content_size_in_bytes")?;
        content.model_content_size_in_bytes = size.unwrap_or_default();
        Ok(content)
    }

    /// What `fields` say of the content for `function`.
    fn described(fields: &Fields, function: Function) -> Result<Self, Refusal> {
        let named = text(fields, "model_format")?;
        let format = match named.map(|name| name.to_uppercase()).as_deref() {
            None => return Err(Refusal::bad("model format is null")),
            Some("ONNX") => Format::Onnx,
            Some("TORCH_SCRIPT") => Format::TorchScript,
            Some(_) => return Err(Refusal::bad("Wrong model format")),
        };
        Ok(Self {
            function,
            model_format: format,
            version: text(fields, "version")?,
            url: text(fields, "url")?,
            model_content_hash_value: text(fields, "model_content_hash_value")?,
            model_content_size_in_bytes: 0,
            total_chunks: None,
        })
    }

    /// The directory of the pretrained model `name` in the `repository`, and the name of its archive there.
    ///
    /// # Errors
    ///
    /// The name or the version cannot be part of an address.
    pub fn pretrained(&self, repository: &str, name: &str) -> Result<(String, String), Refusal> {
        let version = self.version.as_deref().unwrap_or_default();
        let is_plain = |part: &str| {
            let known = |char: char| char.is_ascii_alphanumeric() || "._-/".contains(char);
            !part.is_empty() && part.chars().all(known) && !part.split('/').any(|step| step == "..")
        };
        if !is_plain(name) || !is_plain(version) {
            return Err(Refusal::bad(
                "This model is not in the pre-trained model list, please check your parameters.",
            ));
        }
        let format = self.model_format.name();
        // `huggingface/sentence-transformers/x` has an archive called `sentence-transformers_x-<version>-<format>.zip`.
        let file = name.split_once('/').map_or(name, |(_, rest)| rest);
        let file = file.replace('/', "_");
        let repository = repository.trim_end_matches('/');
        Ok((
            format!("{repository}/{name}/{version}/{format}"),
            format!("{file}-{version}-{format}.zip"),
        ))
    }

    /// Adds what the API shows of it to `shown`.
    pub(crate) fn show(&self, shown: &mut Map<String, Value>) {
        let size = self.model_content_size_in_bytes;
        let chunks = self.total_chunks.map(u64::from);
        let chunks = chunks.unwrap_or_else(|| size.div_ceil(CHUNK));
        shown.extend([
            ("algorithm".to_owned(), json!(self.function)),
            ("model_format".to_owned(), json!(self.model_format)),
            ("model_content_size_in_bytes".to_owned(), json!(size)),
            (
                "model_content_hash_value".to_owned(),
                json!(self.model_content_hash_value),
            ),
            ("total_chunks".to_owned(), json!(chunks)),
        ]);
    }
}

/// The configuration of a model that runs inside Edgewit. One for vectors has to say what those are.
///
/// # Errors
///
/// Something is missing.
pub(crate) fn config(value: &Value, function: Function) -> Result<Map<String, Value>, Refusal> {
    let mut config = object(value, "model_config")?.clone();
    let needed = [
        ("model_type", "model type"),
        ("embedding_dimension", "embedding dimension"),
        ("framework_type", "framework type"),
    ];
    let count = match function {
        Function::TextEmbedding => needed.len(),
        _ => 1,
    };
    for (name, what) in &needed[..count] {
        if config.get(*name).is_none_or(Value::is_null) {
            return Err(Refusal::bad(format!("{what} is null")));
        }
    }
    for name in ["framework_type", "pooling_mode"] {
        if let Some(Value::String(name)) = config.get_mut(name) {
            *name = name.to_uppercase();
        }
    }
    Ok(config)
}

#[cfg(test)]
mod tests;
