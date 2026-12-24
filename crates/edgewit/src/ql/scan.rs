//! Going through the hits of a statement whose condition, order or groups are computed (ADR 0238, ADR 0239): a scroll,
//! closed after the last page that is needed.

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
        if !scan.is_done() {
            self.each_page(&select.index, body, |page| {
                scan.add(page, context)?;
                Ok(scan.is_done())
            })
            .await?;
        }
        Ok(scan.finish())
    }

    /// Hands `take` the sources of the hits of `body` on `index`, page by page, until it has enough.
    pub(super) async fn each_page(
        &self,
        index: &str,
        mut body: Value,
        mut take: impl FnMut(Vec<Value>) -> Result<bool, SqlError>,
    ) -> Result<(), SqlError> {
        body["size"] = PAGE.into();
        body["track_total_hits"] = true.into();
        let opened = scroll::start(
            self.held.clone(),
            (self.owner.clone(), self.reader.clone()),
            (index.to_owned(), body.to_string().into()),
            self.request(&body)?,
            (KEEP_ALIVE, Preference::default()),
        );
        let mut answered = match Box::pin(opened).await {
            Ok(answered) => answered,
            Err(response) => return Err(self.answered(response).await),
        };
        let number = answered["_scroll_id"]
            .as_str()
            .and_then(|id| contexts::scroll_id(id).ok());
        let done = loop {
            let page = sources(&answered);
            let is_last = u64::try_from(page.len()).unwrap_or(u64::MAX) < PAGE;
            let has_enough = match take(page) {
                Ok(has_enough) => has_enough,
                Err(error) => break Err(error),
            };
            let Some(number) = number.filter(|_| !is_last && !has_enough) else {
                break Ok(());
            };
            match Box::pin(page_of(
                &self.held,
                number,
                crate::params::duration(KEEP_ALIVE),
            ))
            .await
            {
                Ok(next) => answered = next,
                Err(response) => break Err(self.answered(response).await),
            }
        };
        if let Some(number) = number
            && let Some(context) = self.held.contexts.remove(number)
        {
            freed_parts((&self.held.engine, self.held.cluster.as_ref()), &context).await;
        }
        done
    }
}
