//! What scripts read of a document: its fields, and values that only documents have.

use std::fmt::Debug;

use crate::{
    classes::Done,
    fault::{Fault, plain, thrown},
};

/// A map whose values are only looked up when a script asks for them, such as `doc`.
pub trait Lookup: Debug {
    /// The name of its class in Java.
    fn class(&self) -> &'static str;

    /// The value of `key`.
    ///
    /// # Errors
    ///
    /// Whatever keeps it from being read.
    fn get(&self, key: &str) -> Done;

    fn has(&self, key: &str) -> bool;

    /// What a script gets in its place, once it asks for it: `params._source` is a map like any other.
    ///
    /// # Errors
    ///
    /// Whatever keeps it from being read.
    fn whole(&self) -> Option<Done> {
        None
    }
}

/// What the values of a field are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Longs,
    Doubles,
    Strings,
    Booleans,
    Dates,
    Points,
    /// Numbers that may be too large for a `long`.
    Unsigned,
    Bytes,
    Addresses,
}

impl FieldKind {
    /// The name of Java's class of the values.
    #[must_use]
    pub const fn class(self) -> &'static str {
        match self {
            Self::Longs => "org.opensearch.index.fielddata.ScriptDocValues.Longs",
            Self::Doubles => "org.opensearch.index.fielddata.ScriptDocValues.Doubles",
            Self::Strings => "org.opensearch.index.fielddata.ScriptDocValues.Strings",
            Self::Booleans => "org.opensearch.index.fielddata.ScriptDocValues.Booleans",
            Self::Dates => "org.opensearch.index.fielddata.ScriptDocValues.Dates",
            Self::Points => "org.opensearch.index.fielddata.ScriptDocValues.GeoPoints",
            Self::Unsigned => "org.opensearch.index.fielddata.ScriptDocValues.UnsignedLongs",
            Self::Bytes => "org.opensearch.index.fielddata.ScriptDocValues.BytesRefs",
            Self::Addresses => {
                "org.opensearch.index.mapper.IpFieldMapper.IpFieldType.IpScriptDocValues"
            }
        }
    }

    /// Why there is no value at `at` among `len`.
    #[must_use]
    pub fn outside(self, at: i32, len: usize) -> Fault {
        if len == 0 {
            let why = "A document doesn't have a value for a field! Use doc[<field>].size()==0 to check if a document is missing a field!";
            return thrown("IllegalStateException", why);
        }
        if self == Self::Dates && at >= 0 {
            let why =
                format!("attempted to fetch the [{at}] date when there are only [{len}] dates.");
            return thrown("IndexOutOfBoundsException", why);
        }
        let why = format!("Index {at} out of bounds for length {len}");
        thrown("ArrayIndexOutOfBoundsException", why)
    }
}

/// The refusal to change the values of a field.
pub(crate) fn fixed_values() -> Fault {
    let why = "doc values are unmodifiable";
    thrown("UnsupportedOperationException", why)
}

/// The refusal of everything that a [`Lookup`] does not do.
pub(crate) fn only_looked_up() -> Fault {
    plain("UnsupportedOperationException")
}
