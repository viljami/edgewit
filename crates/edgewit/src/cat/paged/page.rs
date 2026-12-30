//! A page of `_list`, or of the states of streams: which indices or shards it has, and the token that asks for the next one. The order is that of
//! creation, so an index that comes or goes between two pages moves none of the others.

use base64::{
    Engine as _,
    alphabet::STANDARD,
    engine::{DecodePaddingMode::Indifferent, GeneralPurpose, GeneralPurposeConfig},
};
use edgewit_core::{catalog::IndexMeta, error::IndexError};

use super::super::table::Next;
use crate::{error::OpenSearchError, params};

/// What a page is of, with OpenSearch's sizes for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Of {
    Indices,
    Shards,
    /// Of the states of the shards of streams (ADR 0490).
    Streams,
}

/// Where the page before ended.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Last {
    /// The shard, on a page of shards.
    shard: Option<u32>,
    created: u64,
    name: String,
}

#[derive(Debug)]
pub(crate) struct Page {
    size: usize,
    descending: bool,
    after: Option<Last>,
}

const BASE64: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(Indifferent),
);

impl Page {
    /// Reads `size`, `sort` and `next_token`.
    ///
    /// # Errors
    ///
    /// OpenSearch's 400 for a value out of range and for a token that no page gave.
    pub(crate) fn read(of: Of, query: &[(String, String)]) -> Result<Self, OpenSearchError> {
        let (default, most) = match of {
            Of::Indices => (500, 5000),
            Of::Shards => (2000, 20_000),
            Of::Streams => (1000, i32::MAX),
        };
        let size = params::int(query, "size")?.unwrap_or(default);
        let refused = |why: String| Err(OpenSearchError::illegal_argument(why));
        if size <= 0 {
            return refused("size must be greater than zero".to_owned());
        }
        let descending = match params::last(query, "sort") {
            None | Some("asc") => false,
            Some("desc") => true,
            Some(_) => return refused("value of sort can either be asc or desc".to_owned()),
        };
        if of == Of::Shards && size < default {
            return refused(format!("size should at least be [{default}]"));
        }
        if size > most {
            return refused(format!("size should be less than [{most}]"));
        }
        let after = params::last(query, "next_token")
            .map(|token| Last::read(of, token).ok_or_else(tainted))
            .transpose()?;
        Ok(Self {
            size: usize::try_from(size).unwrap_or_default(),
            descending,
            after,
        })
    }

    /// The indices of `metas` on this page, in its order.
    pub(crate) fn indices(&self, metas: Vec<IndexMeta>) -> (Vec<IndexMeta>, Next) {
        let mut left = self.ordered(metas);
        let is_last = left.len() <= self.size;
        left.truncate(self.size);
        let last = left.last().filter(|_| !is_last);
        let next = last.map(|meta| Last::of(meta, None).token());
        (left, Next(next))
    }

    /// The shards of `metas` that are `asked` for on this page, in its order. A shard is there with all its copies or not at all.
    ///
    /// # Errors
    ///
    /// OpenSearch's 400 when a shard has more copies than fit in a page.
    pub(crate) fn shards(
        &self,
        metas: Vec<IndexMeta>,
        asked: impl Fn(u32) -> bool,
    ) -> Result<(Vec<(IndexMeta, u32)>, Next), OpenSearchError> {
        let mut shards: Vec<(IndexMeta, u32)> = Vec::new();
        let mut count = 0;
        for meta in self.ordered(metas) {
            let copies = usize::try_from(meta.settings.copies()).unwrap_or(usize::MAX);
            if copies > self.size {
                return Err(OpenSearchError::illegal_argument(
                    "size value should be greater than the replica count of all indices, so that all primary and \
                     replicas of a shard show up in single page",
                ));
            }
            let shards_left = self.first_shard(&meta)..meta.settings.number_of_shards;
            for shard in shards_left.filter(|shard| asked(*shard)) {
                count += copies;
                if count > self.size {
                    let last = shards.last();
                    let next = last.map(|(meta, shard)| Last::of(meta, Some(*shard)).token());
                    return Ok((shards, Next(next)));
                }
                shards.push((meta.clone(), shard));
            }
        }
        Ok((shards, Next(None)))
    }

    /// `metas` after the page before, in the order of this one. The index in which a page of shards ended is there again.
    fn ordered(&self, mut metas: Vec<IndexMeta>) -> Vec<IndexMeta> {
        if let Some(after) = &self.after {
            metas.retain(|meta| {
                let order = (meta.creation_date, &meta.name).cmp(&(after.created, &after.name));
                let order = if self.descending {
                    order.reverse()
                } else {
                    order
                };
                order.is_gt() || after.shard.is_some() && meta.name == after.name
            });
        }
        metas.sort_by(|one, other| {
            let order = (one.creation_date, &one.name).cmp(&(other.creation_date, &other.name));
            if self.descending {
                order.reverse()
            } else {
                order
            }
        });
        metas
    }

    /// The first shard of `meta` that no page before had.
    fn first_shard(&self, meta: &IndexMeta) -> u32 {
        let after = self.after.as_ref();
        after
            .filter(|after| after.name == meta.name && after.created == meta.creation_date)
            .and_then(|after| after.shard)
            .map_or(0, |shard| shard.saturating_add(1))
    }
}

impl Last {
    fn of(meta: &IndexMeta, shard: Option<u32>) -> Self {
        Self {
            shard,
            created: meta.creation_date,
            name: meta.name.clone(),
        }
    }

    /// OpenSearch's token: the parts joined by `|`, in Base64.
    fn token(&self) -> String {
        let Self {
            shard,
            created,
            name,
        } = self;
        BASE64.encode(match shard {
            Some(shard) => format!("{shard}|{created}|{name}"),
            None => format!("{created}|{name}"),
        })
    }

    fn read(of: Of, token: &str) -> Option<Self> {
        let text = String::from_utf8(BASE64.decode(token).ok()?).ok()?;
        let parts: Vec<&str> = text.trim_end_matches('|').split('|').collect();
        let (shard, created, name) = match (of, parts.as_slice()) {
            (Of::Indices, [created, name]) => (None, *created, *name),
            (Of::Shards | Of::Streams, [shard, created, name]) => {
                (Some(shard.parse().ok()?), *created, *name)
            }
            _ => return None,
        };
        let created = created.parse().ok().filter(|created| *created > 0)?;
        Some(Self {
            shard,
            created,
            name: name.to_owned(),
        })
    }
}

fn tainted() -> OpenSearchError {
    IndexError::parse(
        "Parameter [next_token] has been tainted and is incorrect. Please provide a valid [next_token].",
    )
    .into()
}

#[cfg(test)]
mod tests;
