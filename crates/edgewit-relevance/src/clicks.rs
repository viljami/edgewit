//! Judgments from clicks: a document is as relevant as it was clicked more often than others in its place, "clicks over
//! expected clicks" (COEC).

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::rounded;

/// How often something was seen and clicked.
#[derive(Debug, Default, Clone)]
struct Tally {
    seen: u32,
    clicked: u32,
}

/// A document for a query, and the best place that it had.
#[derive(Debug, Default)]
struct Document {
    tally: Tally,
    best: Option<i64>,
}

/// The events that were read.
#[derive(Debug)]
pub struct Clicks {
    /// Places from this one on say nothing about how often people click there.
    end: i64,
    places: BTreeMap<i64, Tally>,
    queries: BTreeMap<String, BTreeMap<String, Document>>,
}

impl Tally {
    /// Counts an event, unless it is of another kind.
    fn count(&mut self, action: &str) -> bool {
        let count = if action.eq_ignore_ascii_case("click") {
            &mut self.clicked
        } else if action.eq_ignore_ascii_case("impression") {
            &mut self.seen
        } else {
            return false;
        };
        *count += 1;
        true
    }
}

impl Clicks {
    /// No events yet, for documents down to the place `max_rank`.
    #[must_use]
    pub fn new(max_rank: i64) -> Self {
        Self {
            end: max_rank,
            places: BTreeMap::new(),
            queries: BTreeMap::new(),
        }
    }

    /// Counts `event`, a document of the index of UBI events. One that lacks something is passed over.
    pub fn count(&mut self, event: &Value) {
        let what = &event["event_attributes"];
        let (Some(query), Some(id), Some(place), Some(action)) = (
            event["user_query"].as_str(),
            what["object"]["object_id"].as_str(),
            what["position"]["ordinal"].as_i64(),
            event["action_name"].as_str(),
        ) else {
            return;
        };
        self.places.entry(place).or_default().count(action);
        let documents = self.queries.entry(query.to_owned()).or_default();
        let document = documents.entry(id.to_owned()).or_default();
        if document.tally.count(action) {
            document.best = Some(document.best.map_or(place, |best| best.min(place)));
        }
    }

    /// The ratings, as the document of the judgment has them.
    #[must_use]
    pub fn ratings(&self) -> Vec<Value> {
        let queries = self.queries.iter().map(|(query, documents)| {
            let ratings: Vec<Value> = documents
                .iter()
                .map(|(id, document)| json!({"docId": id, "rating": self.rating(document)}))
                .collect();
            json!({"query": query, "ratings": ratings})
        });
        queries.collect()
    }

    fn rating(&self, document: &Document) -> String {
        let place = document.best.filter(|place| (0..self.end).contains(place));
        let place = place.and_then(|place| self.places.get(&place));
        // Clicks where nobody saw anything make this endless, and the rating 0.
        let expected = place.map_or(0.0, |place| {
            let rate = f64::from(place.clicked) / f64::from(place.seen);
            rate * f64::from(document.tally.seen)
        });
        let rating = if expected > 0.0 {
            f64::from(document.tally.clicked) / expected
        } else {
            0.0
        };
        format!("{:.3}", rounded(rating, 3))
    }
}

#[cfg(test)]
mod tests;
