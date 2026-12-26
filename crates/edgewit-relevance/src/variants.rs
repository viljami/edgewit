//! The ways to combine the two queries of a hybrid search that the optimizer tries.

use serde_json::{Value, json};

/// The rank constants that reciprocal rank fusion is tried with.
const RANK_CONSTANTS: [u32; 5] = [1, 5, 10, 20, 60];

/// The normalizations and combinations that go together.
const TECHNIQUES: [(&str, &str); 7] = [
    ("min_max", "arithmetic_mean"),
    ("min_max", "geometric_mean"),
    ("min_max", "harmonic_mean"),
    ("l2", "arithmetic_mean"),
    ("l2", "geometric_mean"),
    ("l2", "harmonic_mean"),
    ("z_score", "arithmetic_mean"),
];

/// One way to combine two queries.
#[derive(Debug, Clone, PartialEq)]
pub enum Variant {
    Ranks {
        constant: u32,
    },
    Scores {
        normalization: &'static str,
        combination: &'static str,
        /// The weight of the first query in tenths. The second has the rest.
        first: u8,
    },
}

/// All that are tried.
#[must_use]
pub fn all() -> Vec<Variant> {
    let ranks = RANK_CONSTANTS.map(|constant| Variant::Ranks { constant });
    let scores = TECHNIQUES.iter().flat_map(|(normalization, combination)| {
        (0..=10).map(|first| Variant::Scores {
            normalization,
            combination,
            first,
        })
    });
    ranks.into_iter().chain(scores).collect()
}

fn weights(first: u8) -> [f64; 2] {
    [first, 10 - first].map(|tenths| f64::from(tenths) / 10.0)
}

impl Variant {
    /// The parameters, as the document of the variant has them.
    #[must_use]
    pub fn parameters(&self) -> Value {
        match self {
            Self::Ranks { constant } => json!({"combination": "rrf", "rank_constant": constant}),
            Self::Scores {
                normalization,
                combination,
                first,
            } => json!({
                "normalization": normalization, "combination": combination, "weights": weights(*first)
            }),
        }
    }

    /// The parameters as text.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Self::Ranks { constant } => format!("combination=rrf, rank_constant={constant}"),
            Self::Scores {
                normalization,
                combination,
                first,
            } => {
                let [one, two] = weights(*first);
                format!(
                    "combination={combination}, normalization={normalization}, weights={one};{two}"
                )
            }
        }
    }

    /// The search pipeline that combines the queries this way.
    #[must_use]
    pub fn pipeline(&self) -> Value {
        let processor = match self {
            Self::Ranks { constant } => json!({"score-ranker-processor": {
                "combination": {"technique": "rrf", "rank_constant": constant}
            }}),
            Self::Scores {
                normalization,
                combination,
                first,
            } => json!({"normalization-processor": {
                "normalization": {"technique": normalization},
                "combination": {"technique": combination, "parameters": {"weights": weights(*first)}},
            }}),
        };
        json!({"phase_results_processors": [processor]})
    }
}

/// Checks that the body of a search has a hybrid query of two others, which is what the variants combine.
///
/// # Errors
///
/// Why it is no such search, in OpenSearch's words.
pub fn check(body: &Value) -> Result<(), String> {
    let query = body["query"]
        .as_object()
        .ok_or("search configuration must have at least one query")?;
    let hybrid = query.get("hybrid").and_then(Value::as_object);
    let hybrid = hybrid.ok_or("query in search configuration must be of type hybrid")?;
    let queries = hybrid.get("queries").and_then(Value::as_array);
    let queries =
        queries.ok_or("hybrid query in search configuration does not have sub-queries")?;
    if queries.len() != 2 {
        return Err(format!(
            "invalid hybrid query: expected exactly [2] sub-queries but found [{}]",
            queries.len()
        ));
    }
    if body["search_pipeline"]
        .as_object()
        .is_some_and(|pipeline| !pipeline.is_empty())
    {
        return Err("search pipeline is not allowed in search request".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
