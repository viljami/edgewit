//! The stemmers as OpenSearch's `stemmer` and `snowball` filters name them.
//! <https://docs.opensearch.org/3.10/analyzers/token-filters/stemmer/>

use waken_snowball::Algorithm;

use super::Stemmer;
use crate::{
    analysis::params::Params,
    error::{ErrorKind, IndexError},
};

/// Snowball's languages that OpenSearch's `stemmer` finds by the name of a class only, so in one spelling.
const CLASS_ONLY: [&str; 4] = ["nepali", "serbian", "tamil", "yiddish"];

/// The stemmer that `stemmer` has for `language`: one of Lucene's own, or else Snowball's.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a language it does not know.
pub fn of_stemmer(language: &str) -> Result<Stemmer, IndexError> {
    let lower = language.to_lowercase();
    Ok(match lower.as_str() {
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
        "kstem" | "light_english" | "lightenglish" => Stemmer::Krovetz,
        "light_finish" | "lightfinish" | "light_finnish" | "lightfinnish" => Stemmer::LightFinnish,
        "light_french" | "lightfrench" => Stemmer::French,
        "light_german" | "lightgerman" => Stemmer::German,
        "light_hungarian" | "lighthungarian" => Stemmer::LightHungarian,
        "light_italian" | "lightitalian" => Stemmer::Italian,
        "light_norwegian" | "lightnorwegian" => Stemmer::LightNorwegian,
        "light_nynorsk" | "lightnynorsk" => Stemmer::LightNynorsk,
        "light_portuguese" | "lightportuguese" => Stemmer::Portuguese,
        "light_russian" | "lightrussian" => Stemmer::LightRussian,
        "light_spanish" | "lightspanish" => Stemmer::Spanish,
        "light_swedish" | "lightswedish" => Stemmer::LightSwedish,
        "minimal_english" | "minimalenglish" => Stemmer::MinimalEnglish,
        "minimal_french" | "minimalfrench" => Stemmer::MinimalFrench,
        "minimal_galician" => Stemmer::MinimalGalician,
        "minimal_german" | "minimalgerman" => Stemmer::MinimalGerman,
        "minimal_norwegian" => Stemmer::MinimalNorwegian,
        "minimal_nynorsk" | "minimalnynorsk" => Stemmer::MinimalNynorsk,
        "minimal_portuguese" | "minimalportuguese" => Stemmer::MinimalPortuguese,
        "plural_english" | "pluralenglish" => Stemmer::PluralEnglish,
        "portuguese_rslp" => Stemmer::PortugueseRslp,
        "persian" => Stemmer::Persian,
        "porter2" => Stemmer::OlderEnglish,
        "sorani" => Stemmer::Sorani,
        name if CLASS_ONLY.contains(&name) => return of_snowball(language),
        name => return of_snowball(name).or_else(|_| of_snowball(language)),
    })
}

/// The language that the settings of a `snowball` filter or analyzer name.
#[must_use]
pub fn language(params: &Params) -> String {
    let language = params.string("language").or_else(|| params.string("name"));
    language.unwrap_or_else(|| "English".to_owned())
}

/// Snowball's stemmer for `language`, whose first letter may be a capital.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a language it does not know.
pub fn of_snowball(language: &str) -> Result<Stemmer, IndexError> {
    let mut chars = language.chars();
    let first = chars.next().map(String::from).unwrap_or_default();
    of_class(&format!("{}{}", first.to_uppercase(), chars.as_str()))
}

/// Snowball's stemmer whose class in Lucene is `class` and then `Stemmer`, such as `English`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` when there is no such class.
pub fn of_class(class: &str) -> Result<Stemmer, IndexError> {
    let algorithm = match class {
        "Norwegian" => return Ok(Stemmer::Norwegian),
        "Swedish" => return Ok(Stemmer::Swedish),
        "Arabic" => Algorithm::Arabic,
        "Armenian" => Algorithm::Armenian,
        "Basque" => Algorithm::Basque,
        "Catalan" => Algorithm::Catalan,
        "Danish" => Algorithm::Danish,
        "Dutch" => Algorithm::DutchPorter,
        "English" => return Ok(Stemmer::OlderEnglish),
        "Estonian" => Algorithm::Estonian,
        "Finnish" => Algorithm::Finnish,
        "French" => return Ok(Stemmer::OlderFrench),
        "German" | "German2" => return Ok(Stemmer::OlderGerman),
        "Greek" => Algorithm::Greek,
        "Hindi" => Algorithm::Hindi,
        "Hungarian" => Algorithm::Hungarian,
        "Indonesian" => Algorithm::Indonesian,
        "Irish" => Algorithm::Irish,
        "Italian" => Algorithm::Italian,
        "Lithuanian" => Algorithm::Lithuanian,
        "Nepali" => Algorithm::Nepali,
        "Porter" => Algorithm::Porter,
        "Portuguese" => Algorithm::Portuguese,
        "Romanian" => Algorithm::Romanian,
        "Russian" => Algorithm::Russian,
        "Serbian" => Algorithm::Serbian,
        "Spanish" => return Ok(Stemmer::OlderSpanish),
        "Tamil" => Algorithm::Tamil,
        "Turkish" => return Ok(Stemmer::OlderTurkish),
        "Yiddish" => Algorithm::Yiddish,
        _ => {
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
