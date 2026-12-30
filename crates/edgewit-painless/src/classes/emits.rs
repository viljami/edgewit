//! `emit`, by which the script of a `derived` field gives the values of the field. Whoever runs the script takes them
//! ([`Limits::help`](crate::run::Limits)).

use super::{Listed, given::nothing};

/// The class of the functions.
pub(super) const FUNCTIONS: &str = "org.opensearch.script.ScriptEmitValues";

pub(super) const CLASSES: &[Listed] = &[Listed {
    name: FUNCTIONS,
    within: Some("derived_field"),
    has: &[
        ("static void emit(Object)", |run, of| {
            run.help("emit", of)?;
            Ok(nothing())
        }),
        ("static void emit(double,double)", |run, of| {
            run.help("emit", of)?;
            Ok(nothing())
        }),
    ],
    ..Listed::PLAIN
}];
