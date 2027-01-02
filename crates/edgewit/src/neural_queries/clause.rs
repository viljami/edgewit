//! One query of a search that needs a model, on a field whose meaning may differ between indices.

use edgewit_core::{
    catalog::IndexMeta,
    fields::mapped,
    mapping::FieldType,
    search::neural::{
        self,
        semantic::{self, Placed},
    },
};
use edgewit_neural_stats::usage::{self, Usage};
use serde_json::{Map, Value};

use super::{Answer, asking::Asking};
use crate::error::OpenSearchError;

/// Which queries are looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    /// Those that name their model, before users and roles are checked. They ask it as a request of its own.
    Plain,
    /// Those on `semantic` fields, whose indices name it: only what is left of the indices for the user counts.
    Semantic,
    /// Both, for a search that was made after the checks.
    All,
}

/// What a query is on some of the indices.
pub struct Part {
    /// The indices; none for a query that is the same on all.
    on: Option<(Vec<String>, Placed)>,
    pub asking: Asking,
}

impl Part {
    /// Whether it is the query as it was given.
    pub const fn is_plain(&self) -> bool {
        self.on.is_none()
    }

    /// Whether its query is right as it is.
    pub fn stays(&self) -> bool {
        self.is_plain() && self.asking.model().is_none()
    }
}

/// A query of a search.
pub struct Clause {
    /// The object that it is in.
    given: Map<String, Value>,
    /// What it is; nothing for one that stays as it is.
    pub parts: Result<Vec<Part>, OpenSearchError>,
    /// Whether it finds nothing in some of the indices.
    is_partial: bool,
}

impl Clause {
    /// Reads the one in `clause`; `None` for a wrong one.
    pub fn read(clause: &Map<String, Value>) -> Option<Self> {
        let parts = if neural::is_refused(clause) {
            Vec::new()
        } else {
            let asking = Asking::read(clause)?;
            vec![Part { on: None, asking }]
        };
        Some(Self {
            given: clause.clone(),
            parts: Ok(parts),
            is_partial: false,
        })
    }

    /// What it is on the indices `metas`; `model` is that of the pipeline for a field. One that is not one of `which` stays as
    /// it is.
    pub fn place(
        &mut self,
        which: Which,
        metas: &[IndexMeta],
        model: impl FnOnce(&str) -> Option<String>,
    ) {
        let Ok(parts) = &mut self.parts else {
            return;
        };
        if let [
            Part {
                asking: Asking::Words(query),
                ..
            },
        ] = parts.as_mut_slice()
        {
            let mut fields = metas
                .iter()
                .map(|meta| mapped(&meta.mappings, &query.field));
            query.is_by_number = fields.any(|field| field == Some(&FieldType::SparseVector));
        }
        let searched = match parts.as_slice() {
            [
                Part {
                    asking: Asking::Vector(query),
                    ..
                },
            ] => {
                let searched = semantic::searched(&query.field, metas);
                searched.map(|searched| (!searched.is_empty()).then(|| (query.clone(), searched)))
            }
            _ => Ok(None),
        };
        self.parts = match (searched, which) {
            (Ok(None), Which::Plain | Which::All) => return,
            (Ok(None), Which::Semantic) | (_, Which::Plain) => Ok(Vec::new()),
            (Err(refused), _) => Err(refused.into()),
            (Ok(Some((mut query, searched))), _) => {
                query.model = query.model.or_else(|| model(&query.field));
                let indices = searched.iter().map(|searched| searched.indices.len());
                self.is_partial = indices.sum::<usize>() < metas.len();
                let parts = searched.into_iter().map(|searched| {
                    let placed = searched.place(&query, &self.given)?;
                    let asking = Asking::read(&placed.clause);
                    Ok(asking.map(|asking| Part {
                        on: Some((searched.indices, placed)),
                        asking,
                    }))
                });
                let parts: Result<Vec<Option<Part>>, OpenSearchError> = parts.collect();
                parts.map(|parts| parts.into_iter().flatten().collect())
            }
        };
    }

    /// The query when it is the same on all indices.
    pub fn plain(&mut self) -> Option<&mut Asking> {
        let parts = self.parts.as_mut().ok()?;
        let part = parts.first_mut().filter(|part| part.on.is_none())?;
        Some(&mut part.asking)
    }

    /// What it is counted as, which is known once it is placed.
    pub fn usage(&self) -> Vec<Usage> {
        let parts = self.parts.iter().flatten();
        let parts = parts.filter(|part| part.on.is_some());
        parts
            .map(|part| match part.asking {
                Asking::Vector(_) => usage::SEMANTIC_DENSE,
                Asking::Words(_) => usage::SEMANTIC_SPARSE,
            })
            .collect()
    }

    /// Writes it into `clause`, with the answers that `answer` has for what it asks.
    pub fn write<'a>(
        &self,
        clause: &mut Map<String, Value>,
        answer: impl Fn(&Asking) -> Option<&'a Answer>,
    ) {
        let parts = match &self.parts {
            Ok(parts) => parts,
            Err(refused) => {
                let (kind, reason) = refused.said();
                return neural::refuse(clause, (kind, reason, refused.status().as_u16()));
            }
        };
        let mut queries = Vec::new();
        for part in parts {
            let answer = match answer(&part.asking) {
                Some(Err((kind, reason, status))) => {
                    return neural::refuse(clause, (kind, reason, *status));
                }
                Some(Ok(answer)) => Some(answer.clone()),
                None => None,
            };
            let Some((indices, placed)) = &part.on else {
                if let Some(answer) = answer {
                    part.asking.answered(clause, answer);
                }
                return;
            };
            let mut placed = placed.clone();
            if let Some(answer) = answer {
                part.asking.answered(&mut placed.clause, answer);
            }
            queries.push((indices.clone(), placed.whole()));
        }
        match queries.as_slice() {
            [] => {}
            [(_, query)] if !self.is_partial => clause.clone_from(query),
            _ => semantic::by_index(clause, queries),
        }
    }
}
