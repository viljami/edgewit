//! The indices of a history that is rolled over (ADR 0461 and 0463).

use axum::{Router, http::Method};
use edgewit_core::{
    catalog::IndexMeta,
    engine::Engine,
    rolling::{Rolling, index_at},
};
use serde_json::{Value, json};

use super::{Failed, send};

/// The indices of one history.
#[derive(Debug)]
pub(crate) struct Family {
    /// The alias of the newest one, where the documents go.
    pub write: &'static str,
    /// What the names of all start with.
    pub prefix: &'static str,
    /// What the time that an index is kept counts from.
    pub since: Since,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Since {
    /// When it was made, as in OpenSearch.
    Made,
    /// When the next one was made: nothing in it is deleted before it is that old.
    Next,
}

impl Family {
    /// The index that has the alias.
    pub(crate) fn written(&self, engine: &Engine) -> Option<String> {
        let indices = engine.catalog().list();
        let mut indices = indices.iter();
        let written = indices.find(|index| index.aliases.contains_key(self.write));
        written.map(|index| index.name.clone())
    }

    /// Makes the first index, with this `definition`, unless there is one to write to.
    ///
    /// # Errors
    ///
    /// It cannot be made.
    pub(crate) async fn begin(
        &self,
        api: &Router,
        engine: &Engine,
        mut definition: Value,
        now: i64,
    ) -> Result<(), Failed> {
        let name = index_at(self.prefix, now);
        if engine.catalog().get(&name).is_some() {
            // One from before there was an alias.
            let path = format!("/{name}/_alias/{}", self.write);
            return send(api.clone(), Method::PUT, &path, None).await.map(drop);
        }
        definition["aliases"] = json!({self.write: {}});
        match send(
            api.clone(),
            Method::PUT,
            &format!("/{name}"),
            Some(&definition),
        )
        .await
        {
            Err(failed) if !failed.reason.contains("already exists") => Err(failed),
            _ => Ok(()),
        }
    }

    /// Rolls the history over when its newest index is full or old at `now`, to one with this `definition`, and deletes
    /// those that are kept no longer.
    ///
    /// # Errors
    ///
    /// An index cannot be rolled over or deleted.
    pub(crate) async fn tidy(
        &self,
        api: &Router,
        engine: &Engine,
        (rolling, mut definition): (&Rolling, Value),
        now: i64,
    ) -> Result<(), Failed> {
        let next = index_at(self.prefix, now);
        // There is one new index a day at most, as its name says.
        let is_new = engine.catalog().get(&next).is_none();
        if rolling.enabled && is_new && self.written(engine).is_some() {
            definition["conditions"] = json!({
                "max_docs": rolling.most,
                "max_age": format!("{}ms", rolling.oldest.as_millis()),
            });
            let path = format!("/{}/_rollover/{next}", self.write);
            send(api.clone(), Method::POST, &path, Some(&definition)).await?;
        }
        for name in self.old(&engine.catalog().list(), rolling, now) {
            send(api.clone(), Method::DELETE, &format!("/{name}"), None).await?;
        }
        Ok(())
    }

    /// Those of `indices` that are kept no longer at `now`.
    fn old(&self, indices: &[IndexMeta], rolling: &Rolling, now: i64) -> Vec<String> {
        let kept = i64::try_from(rolling.kept.as_millis()).unwrap_or(i64::MAX);
        let oldest = u64::try_from(now.saturating_sub(kept)).unwrap_or_default();
        let ours = indices.iter();
        let mut ours: Vec<&IndexMeta> = ours
            .filter(|index| index.name.starts_with(self.prefix))
            .collect();
        ours.sort_by_key(|index| (index.creation_date, &index.name));
        let next = ours.iter().skip(1).map(|next| Some(next.creation_date));
        let is_old = |(index, next): &(&&IndexMeta, Option<u64>)| {
            let since = match (self.since, next) {
                (Since::Next, Some(next)) => *next,
                _ => index.creation_date,
            };
            // One from before there was an alias stays as well until there is a next one.
            let is_newest = index.aliases.contains_key(self.write)
                || self.since == Since::Next && next.is_none();
            since < oldest && !(rolling.enabled && is_newest)
        };
        let old = ours.iter().zip(next.chain([None])).filter(is_old);
        old.map(|(index, _)| index.name.clone()).collect()
    }
}

/// When the indices of a history were last looked at.
#[derive(Debug, Default)]
pub(crate) struct Looked(Option<i64>);

impl Looked {
    /// Whether that is due again at `now`; then it counts as done.
    pub(crate) fn is_due(&mut self, rolling: &Rolling, now: i64) -> bool {
        let every = i64::try_from(rolling.every.as_millis()).unwrap_or(i64::MAX);
        let is_due = self.0.is_none_or(|last| now.saturating_sub(last) >= every);
        if is_due {
            self.0 = Some(now);
        }
        is_due
    }
}

#[cfg(test)]
mod tests;
