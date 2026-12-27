//! `WordPiece`: words cut into the longest pieces that a vocabulary has, which is how BERT reads a text.
//! [`bert`] has the vocabulary of the most common such model.

#![forbid(unsafe_code)]

pub mod bert;
pub mod chars;
mod pieces;

pub use pieces::cut;
