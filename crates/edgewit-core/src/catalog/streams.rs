//! The data streams of a catalog (ADR 0130).

use std::collections::BTreeSet;

use super::{Catalog, IndexMeta, Indices, Reach, glob_matches, resolve_in};
use crate::{
    data_stream::{self, Backing, Stream},
    error::IndexError,
};

impl Catalog {
    /// The data streams `names` selects ([`data_stream::select`]).
    ///
    /// # Errors
    ///
    /// Those of [`data_stream::select`].
    pub fn streams(&self, names: Option<&str>) -> Result<Vec<data_stream::Stream>, IndexError> {
        data_stream::select(&self.lock(), names)
    }

    /// The data stream `name`, if there is one.
    #[must_use]
    pub fn stream(&self, name: &str) -> Option<Stream> {
        data_stream::select(&self.lock(), Some(name))
            .ok()?
            .into_iter()
            .find(|stream| stream.name == name)
    }

    /// Adds `next` to its stream, whose newest backing index must still be `newest`.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` when the stream was deleted or rolled over meanwhile, or `i_o_exception`.
    pub fn extend_stream(&self, newest: &str, next: IndexMeta) -> Result<(), IndexError> {
        self.transact(|indices| {
            let stream = next.stream().unwrap_or_default();
            if data_stream::write_index(indices, stream).is_none_or(|meta| meta.name != newest) {
                return Err(IndexError::illegal_argument(format!(
                    "data stream [{stream}] changed while it was rolled over, [{newest}] is no longer its write index"
                )));
            }
            indices.insert(next.name.clone(), next);
            Ok(())
        })
    }

    /// Whether `name` is a data stream.
    #[must_use]
    pub fn has_stream(&self, name: &str) -> bool {
        data_stream::exists(&self.lock(), name)
    }

    /// The names of the data streams.
    #[must_use]
    pub fn stream_names(&self) -> BTreeSet<String> {
        let indices = self.lock();
        let names = indices.values().filter_map(IndexMeta::stream);
        names.map(str::to_owned).collect()
    }

    /// Makes the existing indices `names` backing indices as `backing` says, in one commit: a restore puts the indices of
    /// a data stream back one by one, then calls this. Names that cannot be its backing indices are left as they are.
    ///
    /// # Errors
    ///
    /// `illegal_state_exception` when an index or alias has the stream's name, or `i_o_exception`.
    pub fn adopt(&self, backing: &Backing, names: &[String]) -> Result<(), IndexError> {
        self.transact(|indices| {
            for name in names {
                if data_stream::is_backing_name(name, &backing.stream)
                    && let Some(meta) = indices.get_mut(name)
                {
                    meta.data_stream = Some(backing.clone());
                }
            }
            data_stream::check_names(indices)
        })
    }

    /// Deletes every data stream that a part of `names` (names, `*` globs, `_all`) matches, with its backing indices,
    /// in one commit. Returns the deleted indices, so their documents can go too.
    ///
    /// # Errors
    ///
    /// `i_o_exception`.
    pub fn delete_streams(&self, names: &str) -> Result<Vec<IndexMeta>, IndexError> {
        let mut indices = self.lock();
        let (deleted, kept): (Indices, Indices) =
            indices.clone().into_iter().partition(|(_, meta)| {
                meta.stream()
                    .is_some_and(|stream| names.split(',').any(|part| glob_matches(part, stream)))
            });
        if !deleted.is_empty() {
            self.replace(&mut indices, kept)?;
        }
        Ok(deleted.into_values().collect())
    }

    /// [`Catalog::resolve`] where a data stream is no index, as for aliases and for closing.
    ///
    /// # Errors
    ///
    /// Those of [`Catalog::resolve`], with the name of a stream as a missing one.
    pub fn resolve_without_streams(&self, expr: &str) -> Result<Vec<String>, IndexError> {
        resolve_in(&self.lock(), expr, Reach::Aliases)
    }

    /// The indices closing `expr` closes: a data stream is none of them, nor may one take a stream's writes.
    ///
    /// # Errors
    ///
    /// Those of [`Catalog::resolve_without_streams`], and `illegal_argument_exception` for write indices.
    pub fn resolve_to_close(&self, expr: &str) -> Result<Vec<String>, IndexError> {
        let indices = self.lock();
        let names = resolve_in(&indices, expr, Reach::Aliases)?;
        data_stream::check_closable(&indices, &names)?;
        Ok(names)
    }
}
