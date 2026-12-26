//! The general category of a character, from which both kinds of breaks take their classes.

use icu_properties::{CodePointMapData, props::GeneralCategory};

pub(super) fn category(c: char) -> GeneralCategory {
    CodePointMapData::<GeneralCategory>::new().get(c)
}
