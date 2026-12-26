//! What an agent notes for itself while it works.

use edgewit_ml::Refusal;
use serde_json::Value;

use crate::{Params, call::listed, is_on};

/// The parameter with the notes, a list in JSON.
pub const NOTES: &str = "_scratchpad_notes";

fn kept(params: &Params) -> Vec<String> {
    let notes = params.get(NOTES).and_then(|notes| listed(notes));
    notes.unwrap_or_default()
}

fn shown(notes: &[String]) -> String {
    format!("- {}", notes.join("\n- "))
}

fn keep(params: &mut Params, notes: Vec<String>) {
    params.insert(NOTES.to_owned(), Value::from(notes).to_string());
}

/// Adds the `notes` of `params` to those that there are, and says so.
///
/// # Errors
///
/// There are none to add.
pub fn write(params: &mut Params) -> Result<String, Refusal> {
    let new = params.get("notes").filter(|note| !note.is_empty()).cloned();
    let new = new
        .ok_or_else(|| Refusal::bad("Parameter 'notes' is required for WriteToScratchPadTool."))?;
    let mut notes = kept(params);
    notes.push(new.clone());
    let answer = if is_on(params, "return_history") {
        format!("Scratchpad updated. Full content:\n{}", shown(&notes))
    } else {
        format!("Wrote to scratchpad: {new}")
    };
    keep(params, notes);
    Ok(answer)
}

/// The notes of `params`, with the `persistent_notes` that an agent always has.
#[must_use]
pub fn read(params: &mut Params) -> String {
    let mut notes = kept(params);
    let always = params.get("persistent_notes");
    let always = always.filter(|note| !note.is_empty() && !notes.contains(note));
    notes.extend(always.cloned());
    let answer = if notes.is_empty() {
        "Scratchpad is empty.".to_owned()
    } else {
        format!("Notes from scratchpad:\n{}", shown(&notes))
    };
    keep(params, notes);
    answer
}

#[cfg(test)]
mod tests;
