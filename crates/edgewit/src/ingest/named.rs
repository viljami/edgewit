//! The pipelines that the settings of indices name, and their `semantic` fields, looked up once for all the documents of a request.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use edgewit_core::{engine::Engine, ingest::semantic::Plan};

use super::apply::new_or_known;

/// What a document goes through on its way to one index.
#[derive(Debug, Default)]
pub(super) struct Pipelines {
    /// `index.default_pipeline`.
    pub default: Option<String>,
    /// `index.final_pipeline`, but for `_none`.
    pub last: Option<String>,
    /// Its `semantic` fields.
    pub semantic: Option<Plan>,
}

/// Those of the indices that documents went to so far.
pub(super) struct Named<'a> {
    pub engine: &'a Engine,
    known: RefCell<HashMap<String, Rc<Pipelines>>>,
}

impl<'a> Named<'a> {
    pub fn on(engine: &'a Engine) -> Self {
        Self {
            engine,
            known: RefCell::default(),
        }
    }

    /// The pipelines that `index`, an index or an alias, names.
    pub fn by(&self, index: &str) -> Rc<Pipelines> {
        if let Some(known) = self.known.borrow().get(index) {
            return Rc::clone(known);
        }
        let meta = new_or_known(self.engine, index);
        let semantic = meta.as_ref().and_then(Plan::of);
        let settings = meta.map(|meta| meta.settings).unwrap_or_default();
        let pipelines = Rc::new(Pipelines {
            default: settings.default_pipeline,
            last: settings.final_pipeline.filter(|id| id != "_none"),
            semantic,
        });
        let mut known = self.known.borrow_mut();
        known.insert(index.to_owned(), Rc::clone(&pipelines));
        pipelines
    }
}
