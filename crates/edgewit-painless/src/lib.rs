//! Painless, the script language of OpenSearch: read, checked and run without Java.
//!
//! [`parser::parse`] reads a script, [`check::check`] finds its types and names, and [`run::run`] runs it on values.

#![forbid(unsafe_code)]

pub mod ast;
pub mod check;
pub mod classes;
pub mod code;
pub mod fault;
pub mod lexer;
pub mod map;
pub mod moving;
pub mod parser;
pub mod pattern;
pub mod run;
mod script;
pub mod time;
pub mod types;
pub mod value;
pub use script::{Position, Report, Script};

#[cfg(test)]
mod tests;
