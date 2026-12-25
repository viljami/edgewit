//! The `multiplexer` filter, after OpenSearch's `MultiplexerTokenFilterFactory`: what several chains of filters make of
//! each word, all at its position.

use super::{Filter, several};
use crate::analysis::token::{Step, Tokens};

/// Runs each word of `tokens` through each of `chains`; an empty one leaves it as it is.
pub fn apply(tokens: &mut Tokens<'_>, chains: &[Vec<Filter>]) {
    let (steps, mut after) = tokens.take();
    if !steps.is_empty() {
        // As in OpenSearch, the words that are gone from the end of the text are not counted.
        after = 0;
    }
    if let [only] = chains {
        // OpenSearch gives a single chain all the words at once.
        tokens.put(steps, after);
        for filter in only {
            filter.apply(tokens);
        }
        return several::once(tokens);
    }
    let mut found: Vec<Step> = Vec::new();
    // The positions of words that a chain took out go to the next word. A chain that takes one out and keeps its position
    // for itself, as `word_delimiter` does, moves the next word back, but not to before the last: there OpenSearch fails.
    let mut gone = 0;
    'words: for (step, token) in steps {
        for (place, chain) in chains.iter().enumerate() {
            let own = if place == 0 { step } else { 0 };
            let step = own.saturating_add_signed(std::mem::take(&mut gone));
            if chain.is_empty() {
                found.push((step, token.clone()));
                continue;
            }
            // Filters expect the first word of a text to be at a position of its own.
            let moved = u32::from(step == 0);
            let mut alone = Tokens {
                list: Vec::new(),
                budget: tokens.budget.clone(),
                ..tokens.clone()
            };
            alone.put(vec![(step + moved, token.clone())], 0);
            for filter in chain {
                filter.apply(&mut alone);
            }
            let (mut made, left) = alone.take();
            tokens.budget = alone.budget;
            match made.first_mut() {
                Some((first, _)) => {
                    *first = first.saturating_sub(moved);
                    gone = left.cast_signed();
                }
                None => gone = left.cast_signed() - moved.cast_signed(),
            }
            found.append(&mut made);
            tokens.refused = alone.refused;
            if tokens.budget.is_spent() || tokens.refused.is_some() {
                break 'words;
            }
        }
    }
    tokens.put(found, after.saturating_add_signed(gone));
    several::once(tokens);
}
