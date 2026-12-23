//! `word_delimiter` and `word_delimiter_graph` from their settings, with the errors of OpenSearch's
//! `WordDelimiterTokenFilterFactory`.

use super::{ALPHA, ALPHANUM, DELIMITER, DIGIT, LOWER, Parts, Rule, UPPER};
use crate::{
    analysis::{char_filter::unescape, filter::words::Words, params::Params, refusal::Refusal},
    error::IndexError,
};

const RULES: [(&str, Rule, bool); 9] = [
    ("generate_word_parts", Rule::Words, true),
    ("generate_number_parts", Rule::Numbers, true),
    ("catenate_words", Rule::JoinWords, false),
    ("catenate_numbers", Rule::JoinNumbers, false),
    ("catenate_all", Rule::JoinAll, false),
    ("split_on_case_change", Rule::Case, true),
    ("preserve_original", Rule::Original, false),
    ("split_on_numerics", Rule::Numerics, true),
    ("stem_english_possessive", Rule::Possessive, true),
];

const GRAPH_RULES: [(&str, Rule, bool); 2] = [
    ("ignore_keywords", Rule::Marked, false),
    ("adjust_offsets", Rule::Offsets, true),
];

const KINDS: [(&str, u8); 6] = [
    ("LOWER", LOWER),
    ("UPPER", UPPER),
    ("ALPHA", ALPHA),
    ("DIGIT", DIGIT),
    ("ALPHANUM", ALPHANUM),
    ("SUBWORD_DELIM", DELIMITER),
];

impl Parts {
    /// The filter that `params` define.
    ///
    /// # Errors
    ///
    /// OpenSearch's error for a setting it cannot read, and Edgewit's for a list in a file.
    pub fn define(params: &Params, graph: bool) -> Result<Self, Refusal> {
        params.refuse(&["type_table_path", "protected_words_path"])?;
        let kinds = params
            .lines("type_table")
            .map(|lines| {
                let kinds = lines.into_iter().map(|(line, rule)| {
                    kind(&rule).map_err(|why| {
                        IndexError::illegal_argument(format!("Line [{line}]: {why}"))
                    })
                });
                kinds.collect::<Result<Vec<_>, IndexError>>()
            })
            .transpose()?;
        let mut on = 0;
        let more = if graph { &GRAPH_RULES[..] } else { &[] };
        for (name, rule, default) in RULES.iter().chain(more) {
            if params.flag(name, *default)? {
                on |= *rule as u16;
            }
        }
        let protected = params.lines("protected_words").unwrap_or_default();
        Ok(Self {
            on,
            kinds,
            protected: Words::new(
                protected.into_iter().map(|(_, word)| word),
                params.flag("protected_words_case", false)?,
            ),
        })
    }
}

/// A rule such as `$ => DIGIT`; the reason when it is none.
fn kind(rule: &str) -> Result<(char, u8), String> {
    let invalid = || format!("Invalid mapping rule: [{rule}]");
    let (character, kind) = rule.rsplit_once("=>").ok_or_else(invalid)?;
    let character = unescape(character.trim()).map_err(|error| error.reason)?;
    let mut chars = character.chars();
    let (Some(character), None) = (chars.next(), chars.next()) else {
        return Err(format!(
            "{}. Only a single character is allowed.",
            invalid()
        ));
    };
    let kind = kind.trim();
    KINDS
        .iter()
        .find(|(name, _)| *name == kind)
        .map(|(_, kind)| (character, *kind))
        .ok_or_else(|| format!("{}. Illegal type.", invalid()))
}
