//! The field types by name: those Edgewit has, and OpenSearch's others.

use super::{
    CompletionField, FieldType, Properties, TextField,
    derived::{DERIVED, no_type},
    flat::FLAT,
    hll::HLL,
    match_only::MATCH_ONLY,
    plane,
    shape::{SHAPE, ShapeField},
    sparse, typing,
    wildcard::WILDCARD,
};
use crate::{decimal::Factor, error::IndexError, sketch::DEFAULT_PRECISION};

/// OpenSearch 3.10's field types that Edgewit does not support.
/// <https://docs.opensearch.org/3.10/field-types/supported-field-types/index/>
pub(super) const UNSUPPORTED_OPENSEARCH_TYPES: &[&str] = &["derived", "star_tree"];

impl FieldType {
    /// The type OpenSearch spells `name`; a date starts with the default format, an object without fields, and a
    /// `scaled_float` with a factor of 1.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "keyword" | WILDCARD => Self::Keyword,
            "long" => Self::Long,
            "integer" => Self::Integer,
            "short" => Self::Short,
            "byte" => Self::Byte,
            "double" => Self::Double,
            "float" => Self::Float,
            "unsigned_long" => Self::UnsignedLong,
            "half_float" => Self::HalfFloat,
            "scaled_float" => Self::ScaledFloat(Factor::default()),
            "boolean" => Self::Boolean,
            "date" => Self::Date(None),
            "date_nanos" => Self::DateNanos(None),
            "ip" => Self::Ip,
            "geo_point" => Self::GeoPoint,
            "text" => Self::Text(TextField::default()),
            MATCH_ONLY => Self::Text(TextField::of_match_only()),
            typing::TYPE => Self::Text(TextField::of_typing()),
            "completion" => Self::Completion(CompletionField::default()),
            "binary" => Self::Binary(false),
            HLL => Self::Hll(DEFAULT_PRECISION),
            FLAT => Self::FlatObject,
            SHAPE => Self::GeoShape(ShapeField::default()),
            plane::POINT => Self::XyPoint,
            plane::SHAPE => Self::XyShape(ShapeField::default()),
            "integer_range" => Self::Range(Box::new(Self::Integer)),
            "long_range" => Self::Range(Box::new(Self::Long)),
            "float_range" => Self::Range(Box::new(Self::Float)),
            "double_range" => Self::Range(Box::new(Self::Double)),
            "date_range" => Self::Range(Box::new(Self::Date(None))),
            "ip_range" => Self::Range(Box::new(Self::Ip)),
            "rank_feature" => Self::RankFeature,
            "rank_features" => Self::RankFeatures,
            sparse::SPARSE_VECTOR => Self::SparseVector,
            "percolator" => Self::Percolator,
            "knn_vector" => Self::Knn(Box::default()),
            "object" => Self::Object(Properties::new()),
            _ => return None,
        })
    }

    /// Whether it holds places, which only queries on places search.
    #[must_use]
    pub const fn is_place(&self) -> bool {
        matches!(
            self,
            Self::GeoPoint | Self::GeoShape(_) | Self::XyPoint | Self::XyShape(_)
        )
    }

    /// The type name as OpenSearch spells it.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Keyword => "keyword",
            Self::Long => "long",
            Self::Integer => "integer",
            Self::Short => "short",
            Self::Byte => "byte",
            Self::Double => "double",
            Self::Float => "float",
            Self::UnsignedLong => "unsigned_long",
            Self::HalfFloat => "half_float",
            Self::ScaledFloat(_) => "scaled_float",
            Self::Boolean => "boolean",
            Self::Date(_) => "date",
            Self::DateNanos(_) => "date_nanos",
            Self::Ip => "ip",
            Self::GeoPoint => "geo_point",
            Self::Text(text) => text.type_name(),
            Self::Completion(_) => "completion",
            Self::Knn(_) => "knn_vector",
            Self::Object(_) => "object",
            Self::Binary(_) => "binary",
            Self::Hll(_) => HLL,
            Self::FlatObject => FLAT,
            Self::GeoShape(_) => SHAPE,
            Self::XyPoint => plane::POINT,
            Self::XyShape(_) => plane::SHAPE,
            Self::RankFeature => "rank_feature",
            Self::RankFeatures => "rank_features",
            Self::SparseVector => sparse::SPARSE_VECTOR,
            Self::Percolator => "percolator",
            Self::Alias(_) => super::alias::ALIAS,
            Self::Range(ends) => match **ends {
                Self::Integer => "integer_range",
                Self::Float => "float_range",
                Self::Double => "double_range",
                Self::Date(_) => "date_range",
                Self::Ip => "ip_range",
                _ => "long_range",
            },
            Self::Multi(_) => self.main().name(),
        }
    }
}

/// The error for a type Edgewit does not map: its own message for an OpenSearch type it does not support (spec §4),
/// OpenSearch's for a type that does not exist.
pub(super) fn unsupported(kind: &str, field: &str) -> IndexError {
    if kind == DERIVED {
        return no_type(kind);
    }
    let reason = if UNSUPPORTED_OPENSEARCH_TYPES.contains(&kind) {
        format!("type [{kind}] on field [{field}] is not supported by Edgewit")
    } else {
        format!("No handler for type [{kind}] declared on field [{field}]")
    };
    IndexError::mapper_parsing(reason)
}
