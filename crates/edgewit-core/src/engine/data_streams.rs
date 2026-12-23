//! Creating and deleting data streams (ADR 0130), and the templates they need.

use serde_json::json;

use super::{Engine, peers::aggregate};
use crate::{
    aggs::values::to_i64,
    catalog::IndexMeta,
    data_stream::{self, Backing, Stream},
    error::IndexError,
    fields,
    mapping::FieldType,
    template::{self, IndexTemplate, hidden},
};

impl Engine {
    /// The first backing index of a new data stream `name`, as its template describes it. Creates nothing yet.
    ///
    /// # Errors
    ///
    /// `resource_already_exists_exception` when the stream exists, `illegal_argument_exception` for a name OpenSearch
    /// refuses or one no template with `data_stream` matches, the template's create body errors, or `i_o_exception`.
    pub fn new_data_stream(&self, name: &str) -> Result<IndexMeta, IndexError> {
        if self.catalog.has_stream(name) {
            return Err(data_stream::already_exists(name));
        }
        data_stream::validate(name)?;
        let (template, field) = self.stream_template(name)?;
        new_backing(name, 1, &template, field)
    }

    /// The backing index that rolling `stream` over adds, as its template describes it now. Creates nothing yet.
    ///
    /// # Errors
    ///
    /// Those of [`Engine::new_data_stream`] about the template.
    pub(crate) fn next_backing(&self, stream: &Stream) -> Result<IndexMeta, IndexError> {
        let (template, field) = self.stream_template(&stream.name)?;
        new_backing(&stream.name, stream.generation() + 1, &template, field)
    }

    /// The composed template of the data stream `name`, and the timestamp field it names.
    fn stream_template(&self, name: &str) -> Result<(IndexTemplate, String), IndexError> {
        let (matching, template) = self.templates.matching(name, false)?.ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "no matching index template found for data stream [{name}]"
            ))
        })?;
        let field = template.data_stream.clone().ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "matching index template [{matching}] for data stream [{name}] has no data stream template"
            ))
        })?;
        Ok((self.components.compose(template)?, field))
    }

    /// The index to create for a write to the missing `name`, from the create body `body`: the first backing index of
    /// a data stream when its template says so, whatever the body, else the index itself. Creates nothing yet.
    ///
    /// # Errors
    ///
    /// Those of [`Engine::new_data_stream`] and [`Engine::new_index`].
    pub fn new_for_write(&self, name: &str, body: &[u8]) -> Result<IndexMeta, IndexError> {
        if self.streams_by_template(name)? {
            return self.new_data_stream(name);
        }
        self.new_index(name, body)
    }

    /// Whether the template of the missing `name` makes it a data stream.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when the templates cannot be read.
    pub fn streams_by_template(&self, name: &str) -> Result<bool, IndexError> {
        Ok(self
            .templates
            .matching(name, false)?
            .is_some_and(|(_, template)| template.data_stream.is_some()))
    }

    /// Deletes the data streams `names` matches ([`crate::catalog::Catalog::delete_streams`]) and their documents.
    ///
    /// # Errors
    ///
    /// `i_o_exception`.
    pub fn delete_streams(&self, names: &str) -> Result<(), IndexError> {
        let deleted = self.catalog.delete_streams(names)?;
        self.drop_shards(&deleted);
        Ok(())
    }

    /// The latest timestamp in `stream` (epoch milliseconds), 0 without documents or when the field is no `date`.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when a shard cannot be read or the cluster does not answer.
    pub fn latest_timestamp(&self, stream: &Stream) -> Result<i64, IndexError> {
        let dated = |meta: &&IndexMeta| {
            matches!(
                fields::lookup(&meta.mappings, &stream.timestamp_field),
                Some(FieldType::Date(_) | FieldType::DateNanos(_))
            )
        };
        let names: Vec<&str> = stream
            .indices
            .iter()
            .filter(dated)
            .map(|meta| meta.name.as_str())
            .collect();
        if names.is_empty() {
            return Ok(0);
        }
        let expr = names.join(",");
        let body = json!({
            "size": 0,
            "aggs": {"latest": {"max": {"field": stream.timestamp_field}}},
        });
        let peers = self.peers();
        let targets = match &peers {
            Some(_) => Vec::new(),
            None => self.targets(&expr)?,
        };
        let answer =
            aggregate(peers.as_deref(), &expr, &targets, &body).map_err(std::io::Error::other)?;
        let latest = &answer["latest"]["value"];
        Ok(latest
            .as_i64()
            .or_else(|| latest.as_f64().map(to_i64))
            .unwrap_or(0))
    }

    /// Stores the index template `name`, unless a data stream would then have no template
    /// ([`template::Templates::put`]).
    ///
    /// # Errors
    ///
    /// Those of [`template::Templates::put`], and `illegal_argument_exception` naming the streams.
    pub fn put_template(
        &self,
        name: &str,
        template: IndexTemplate,
        create_only: bool,
    ) -> Result<(), IndexError> {
        self.templates
            .put_for(name, template, create_only, &self.catalog.stream_names())
    }

    /// Deletes the index template `name`, unless a data stream uses it.
    ///
    /// # Errors
    ///
    /// Those of [`template::Templates::delete`], and `illegal_argument_exception` naming the streams.
    pub fn delete_template(&self, name: &str) -> Result<(), IndexError> {
        self.templates
            .delete_for(name, &self.catalog.stream_names())
    }
}

/// Backing index number `generation` of `stream`: the composed `template` over the mapping of the timestamp field,
/// and always hidden.
fn new_backing(
    stream: &str,
    generation: u64,
    template: &IndexTemplate,
    timestamp_field: String,
) -> Result<IndexMeta, IndexError> {
    let body = template::merge(&template.over_timestamp(&timestamp_field), hidden::HIDE);
    Ok(IndexMeta {
        data_stream: Some(Backing {
            stream: stream.to_owned(),
            timestamp_field,
            aliases: std::collections::BTreeMap::new(),
        }),
        ..super::index_from(&data_stream::backing_name(stream, generation), &body)?
            .with_own_store()?
    })
}

#[cfg(test)]
mod tests;
