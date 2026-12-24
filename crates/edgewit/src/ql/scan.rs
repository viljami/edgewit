//! Going through the hits of a statement whose condition or order is computed (ADR 0238): a scroll, closed after the last
//! page that is needed.

use edgewit_core::sql::{
    SqlError,
    dsl::Search,
    expression::Context,
    parser::Select,
    scan::{PAGE, Scan},
};
use serde_json::Value;

use super::{Runner, sources};
use crate::{
    contexts,
    preference::Preference,
    search::scroll::{self, freed_parts, page_of},
};

/// How long a page may take before the scroll is closed.
const KEEP_ALIVE: &str = "1m";

impl Runner<'_> {
    /// The sources of the hits that `search`, made for `select`, finds and keeps.
    pub(super) async fn scanned(
        &self,
        search: Search,
        select: &Select,
        context: &Context,
    ) -> Result<Vec<Value>, SqlError> {
        let (mut scan, body) = Scan::new(search, select);
        if scan.is_done() {
            return Ok(scan.finish());
        }
        let opened = scroll::start(
            self.held.clone(),
            (self.owner.clone(), self.reader.clone()),
            (select.index.clone(), body.to_string().into()),
            self.request(&body)?,
            (KEEP_ALIVE, Preference::default()),
        );
        let mut answered = match opened.await {
            Ok(answered) => answered,
            Err(response) => return Err(self.answered(response).await),
        };
        let number = answered["_scroll_id"]
            .as_str()
            .and_then(|id| contexts::scroll_id(id).ok());
        let mut failed = None;
        loop {
            let page = sources(&answered);
            let is_last = u64::try_from(page.len()).unwrap_or(u64::MAX) < PAGE;
            if let Err(error) = scan.add(page, context) {
                failed = Some(error);
            }
            let Some(number) = number.filter(|_| !is_last && failed.is_none() && !scan.is_done())
            else {
                break;
            };
            match page_of(&self.held, number, crate::params::duration(KEEP_ALIVE)).await {
                Ok(next) => answered = next,
                Err(response) => {
                    failed = Some(self.answered(response).await);
                    break;
                }
            }
        }
        if let Some(number) = number
            && let Some(context) = self.held.contexts.remove(number)
        {
            freed_parts((&self.held.engine, self.held.cluster.as_ref()), &context).await;
        }
        failed.map_or_else(|| Ok(scan.finish()), Err)
    }
}
