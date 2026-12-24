//! What the suggestions of all shards are together.

use std::collections::{BTreeMap, btree_map};

use serde_json::{Map, Value, json};

use super::{Choice, Entry, Suggest, Suggested, Suggester, Suggestion};
use crate::{
    error::{ErrorKind, IndexError},
    search::sort::score_value,
};

/// The `suggest` of the answer, from what [`super::on_shard`] gave for each shard; `None` when there is no
/// suggestion to show.
///
/// # Errors
///
/// `search_phase_execution_exception` around OpenSearch's `illegal_state_exception` when two indices split the text into different parts.
pub fn reduce(
    suggest: &Suggest,
    shards: Vec<Suggested>,
) -> Result<Option<Map<String, Value>>, IndexError> {
    if suggest.suggestions.is_empty() || shards.is_empty() {
        return Ok(None);
    }
    let mut parts: Vec<_> = suggest
        .suggestions
        .iter()
        .map(|_| (Vec::new(), Vec::new()))
        .collect();
    for (entries, completed) in shards {
        for ((of, _), entries) in parts.iter_mut().zip(entries) {
            of.push(entries);
        }
        for ((_, of), completed) in parts.iter_mut().zip(completed) {
            of.push(completed);
        }
    }
    let named = suggest.suggestions.iter().zip(parts);
    let shown = named.map(|(suggestion, (entries, completed))| {
        let entries = if let Suggester::Completion(completion) = &suggestion.suggester {
            completion.entry(suggestion, completed)
        } else {
            let entries = suggestion.together(entries)?;
            let shown = |entry| shown(entry, &suggestion.suggester);
            Value::Array(entries.into_iter().map(shown).collect())
        };
        Ok((suggestion.name.clone(), entries))
    });
    shown.collect::<Result<_, _>>().map(Some)
}

impl Suggestion {
    fn together(&self, shards: Vec<Vec<Entry>>) -> Result<Vec<Entry>, IndexError> {
        let alone = shards.len() == 1;
        let mut shards = shards.into_iter();
        let mut entries = shards.next().unwrap_or_default();
        for others in shards {
            if others.len() != entries.len() {
                return Err(apart("result", "sizes", &others.len(), &entries.len()));
            }
            for (entry, other) in entries.iter_mut().zip(others) {
                if entry.text != other.text {
                    return Err(apart("entries", "text", &other.text, &entry.text));
                }
                entry.cutoff = entry.cutoff.max(other.cutoff);
                entry.choices.extend(other.choices);
            }
        }
        for entry in &mut entries {
            if !alone {
                self.join(entry);
            }
            entry.choices.truncate(self.shape.size());
        }
        Ok(entries)
    }

    /// Puts the choices of all shards with the same text together, and in order.
    fn join(&self, entry: &mut Entry) {
        let mut joined: BTreeMap<String, Choice> = BTreeMap::new();
        for choice in std::mem::take(&mut entry.choices) {
            match joined.entry(choice.text.clone()) {
                btree_map::Entry::Vacant(place) => {
                    place.insert(choice);
                }
                btree_map::Entry::Occupied(mut same) => {
                    let same = same.get_mut();
                    same.score = same.score.max(choice.score);
                    let either = same.freq.max(choice.freq);
                    let both = same.freq.zip(choice.freq).map(|(a, b)| a + b);
                    same.freq = match self.suggester {
                        Suggester::Phrase(_) => either,
                        _ => both,
                    };
                }
            }
        }
        let mut choices: Vec<Choice> = joined.into_values().collect();
        match &self.suggester {
            Suggester::Term(spelling) => {
                let place = |choice: &Choice| choice.freq.unwrap_or(0);
                choices.sort_by(|a, b| {
                    let (a, b) = ((&*a.text, a.score, place(a)), (&*b.text, b.score, place(b)));
                    spelling.order.compare(a, b)
                });
            }
            // Those of the same score stay in the order of their texts.
            Suggester::Phrase(_) => {
                choices.retain(|choice| f64::from(choice.score) > entry.cutoff);
                choices.sort_by(|a, b| b.score.total_cmp(&a.score));
            }
            // It has its own ([`super::Completion::entry`]).
            Suggester::Completion(_) => {}
        }
        entry.choices = choices;
    }
}

fn apart(
    what: &str,
    of: &str,
    actual: &dyn std::fmt::Display,
    expected: &dyn std::fmt::Display,
) -> IndexError {
    IndexError::of(
        ErrorKind::IllegalStateException,
        format!(
            "Can't merge suggest {what}, this might be caused by suggest calls across multiple indices with different \
             analysis chains. Suggest entries have different {of} actual [{actual}] expected [{expected}]"
        ),
    )
    .in_reduce()
}

fn shown(entry: Entry, suggester: &Suggester) -> Value {
    let choices = entry.choices.into_iter().map(|choice| {
        let mut shown = Map::new();
        shown.insert("text".into(), choice.text.into());
        if let Some(highlighted) = choice.highlighted {
            shown.insert("highlighted".into(), highlighted.into());
        }
        shown.insert("score".into(), score_value(choice.score));
        if let Some(freq) = choice.freq {
            if let Suggester::Phrase(_) = suggester {
                shown.insert("collate_match".into(), (freq > 0).into());
            } else {
                shown.insert("freq".into(), freq.into());
            }
        }
        Value::Object(shown)
    });
    let options: Vec<Value> = choices.collect();
    json!({
        "text": entry.text, "offset": entry.offset, "length": entry.length, "options": options,
    })
}

#[cfg(test)]
mod tests;
