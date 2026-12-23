//! The stemmers as OpenSearch's `stemmer` and `snowball` filters name them.
//! <https://docs.opensearch.org/3.10/analyzers/token-filters/stemmer/>

use waken_snowball::Algorithm;

use super::Stemmer;
use crate::{
    analysis::params::not_supported,
    error::{ErrorKind, IndexError},
};

/// The languages of the `stemmer` filter that Edgewit does not have, without the `_` in their names.
const OPENSEARCH_ONLY: [&str; 18] = [
    "kstem",
    "lightenglish",
    "lightfinish",
    "lightfinnish",
    "lighthungarian",
    "lightnorwegian",
    "lightnynorsk",
    "lightrussian",
    "lightswedish",
    "minimalenglish",
    "minimalfrench",
    "minimalgalician",
    "minimalgerman",
    "minimalnorwegian",
    "minimalnynorsk",
    "minimalportuguese",
    "portugueserslp",
    "german2",
];

/// The stemmer that `stemmer` has for `language`: one of Lucene's own, or else Snowball's.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a language it does not know, and Edgewit's for one it does not have.
pub fn of_stemmer(language: &str) -> Result<Stemmer, IndexError> {
    let name = language.to_lowercase().replace('_', "");
    if OPENSEARCH_ONLY.contains(&name.as_str()) {
        return Err(missing(language));
    }
    Ok(match name.as_str() {
        "arabic" => Stemmer::Arabic,
        "bengali" => Stemmer::Bengali,
        "brazilian" => Stemmer::Brazilian,
        "bulgarian" => Stemmer::Bulgarian,
        "czech" => Stemmer::Czech,
        "english" | "porter" => Stemmer::Porter,
        "galician" => Stemmer::Galician,
        "greek" => Stemmer::Greek,
        "hindi" => Stemmer::Hindi,
        "indonesian" => Stemmer::Indonesian,
        "latvian" => Stemmer::Latvian,
        "lightfrench" => Stemmer::French,
        "lightgerman" => Stemmer::German,
        "lightitalian" => Stemmer::Italian,
        "lightportuguese" => Stemmer::Portuguese,
        "lightspanish" => Stemmer::Spanish,
        "persian" => Stemmer::Persian,
        "porter2" => Stemmer::OlderEnglish,
        "sorani" => Stemmer::Sorani,
        _ => return of_snowball(language),
    })
}

/// Snowball's stemmer for `language`, whose first letter may be a capital.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a language it does not know, and Edgewit's for one it does not have.
pub fn of_snowball(language: &str) -> Result<Stemmer, IndexError> {
    let mut chars = language.chars();
    let first = chars.next().unwrap_or_default();
    let name = format!("{}{}", first.to_lowercase(), chars.as_str());
    let algorithm = match name.as_str() {
        "norwegian" => return Ok(Stemmer::Norwegian),
        "swedish" => return Ok(Stemmer::Swedish),
        "arabic" => Algorithm::Arabic,
        "armenian" => Algorithm::Armenian,
        "basque" => Algorithm::Basque,
        "catalan" => Algorithm::Catalan,
        "danish" => Algorithm::Danish,
        "dutch" => Algorithm::DutchPorter,
        "english" => return Ok(Stemmer::OlderEnglish),
        "estonian" => Algorithm::Estonian,
        "finnish" => Algorithm::Finnish,
        "french" => return Ok(Stemmer::OlderFrench),
        "german" => return Ok(Stemmer::OlderGerman),
        "greek" => Algorithm::Greek,
        "hindi" => Algorithm::Hindi,
        "hungarian" => Algorithm::Hungarian,
        "indonesian" => Algorithm::Indonesian,
        "irish" => Algorithm::Irish,
        "italian" => Algorithm::Italian,
        "lithuanian" => Algorithm::Lithuanian,
        "nepali" => Algorithm::Nepali,
        "porter" => Algorithm::Porter,
        "portuguese" => Algorithm::Portuguese,
        "romanian" => Algorithm::Romanian,
        "russian" => Algorithm::Russian,
        "serbian" => Algorithm::Serbian,
        "spanish" => return Ok(Stemmer::OlderSpanish),
        "tamil" => Algorithm::Tamil,
        "turkish" => return Ok(Stemmer::OlderTurkish),
        "yiddish" => Algorithm::Yiddish,
        "german2" => return Err(missing(language)),
        _ => {
            let class = format!("{}{}", first.to_uppercase(), chars.as_str());
            return Err(IndexError::illegal_argument(format!(
                "Invalid stemmer class specified: {class}"
            ))
            .with_caused_by(IndexError::of(
                ErrorKind::ClassNotFoundException,
                format!("org.tartarus.snowball.ext.{class}Stemmer"),
            )));
        }
    };
    Ok(Stemmer::Snowball(algorithm))
}

fn missing(language: &str) -> IndexError {
    not_supported(
        &format!("the stemmer [{language}]"),
        "see the compatibility page",
    )
}
