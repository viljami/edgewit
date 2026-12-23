//! The stemmers as OpenSearch's `stemmer` and `snowball` filters name them.
//! <https://docs.opensearch.org/3.10/analyzers/token-filters/stemmer/>

use waken_snowball::Algorithm;

use super::Stemmer;
use crate::error::{ErrorKind, IndexError};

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

/// Snowball's stemmer for `language`, whose first letter may be a capital.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a language it does not know.
pub fn of_snowball(language: &str) -> Result<Stemmer, IndexError> {
    let mut chars = language.chars();
    let first = chars.next().map(String::from).unwrap_or_default();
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
        "german" | "german2" => return Ok(Stemmer::OlderGerman),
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
