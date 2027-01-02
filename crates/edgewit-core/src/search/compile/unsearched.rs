//! The fields whose values no term finds.

use super::{Context, shard_error};
use crate::{error::IndexError, mapping::FieldType, search::uncreated};

/// OpenSearch's error for a term on a field whose values no term finds.
pub fn not_exact(ctx: &Context<'_>, path: &str, field: &FieldType) -> IndexError {
    let why = match field {
        FieldType::Binary(_) => "Binary fields do not support searching".to_owned(),
        FieldType::RankFeature | FieldType::RankFeatures | FieldType::SparseVector => {
            let why = format!("Queries on [{}] fields are not supported", field.name());
            return uncreated::refused(ctx, why);
        }
        FieldType::Hll(_) => {
            return uncreated::refused(ctx, "Term queries are not supported on [hll] fields");
        }
        FieldType::Percolator => {
            "Percolator fields are not searchable directly, use a percolate query instead"
                .to_owned()
        }
        FieldType::Knn(_) => {
            format!("KNN vector do not support exact searching, use KNN queries instead: [{path}]")
        }
        _ => format!(
            "Geometry fields do not support exact searching, use dedicated geometry queries instead: [{path}]"
        ),
    };
    shard_error(ctx, why)
}
