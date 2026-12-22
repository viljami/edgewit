//! Finds the terms near a word in a term dictionary without reading the others: tantivy's Levenshtein automaton, started
//! where the terms of a field that share the word's prefix start.

use tantivy::query::DfaWrapper;
use tantivy_fst::Automaton;

/// Accepts `start`, then what `word` accepts, or anything without one.
pub struct After {
    pub start: Vec<u8>,
    pub word: Option<DfaWrapper>,
}

/// Where a key has got to.
#[derive(Clone, Copy)]
pub enum Place {
    /// This many bytes into `start`.
    Start(usize),
    Word(u32),
    /// Off `start`.
    Off,
}

impl After {
    fn at(&self, matched: usize) -> Place {
        if matched == self.start.len() {
            Place::Word(self.word.as_ref().map_or(0, Automaton::start))
        } else {
            Place::Start(matched)
        }
    }
}

impl Automaton for After {
    type State = Place;

    fn start(&self) -> Place {
        self.at(0)
    }

    fn is_match(&self, place: &Place) -> bool {
        match place {
            Place::Word(state) => self.word.as_ref().is_none_or(|word| word.is_match(state)),
            Place::Start(_) | Place::Off => false,
        }
    }

    fn can_match(&self, place: &Place) -> bool {
        match place {
            Place::Start(_) => true,
            Place::Word(state) => self.word.as_ref().is_none_or(|word| word.can_match(state)),
            Place::Off => false,
        }
    }

    fn accept(&self, place: &Place, byte: u8) -> Place {
        match place {
            Place::Start(matched) if self.start[*matched] == byte => self.at(matched + 1),
            Place::Word(state) => Place::Word(
                self.word
                    .as_ref()
                    .map_or(0, |word| word.accept(state, byte)),
            ),
            Place::Start(_) | Place::Off => Place::Off,
        }
    }
}
