//! Where an index's settings put its documents (ADR 0097).

use super::IndexSettings;
use crate::{
    catalog::IndexMeta,
    error::{ErrorKind, IndexError},
    routing::Placement,
};

/// The first version whose nodes place documents by `index.number_of_routing_shards`,
/// `index.routing_partition_size` and the routing of an alias.
pub const SINCE: (u64, u64) = (7, 9);

impl IndexSettings {
    /// How the index spreads its documents over its shards.
    #[must_use]
    pub fn placement(&self) -> Placement {
        let default = Placement::new(self.number_of_shards);
        Placement {
            routing_shards: self.routing_shards.unwrap_or(default.routing_shards),
            partition: self.routing_partition_size.unwrap_or(1),
            ..default
        }
    }
}

/// Checks the partition size of the new index `meta`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` when the partition is not smaller than the routing shards, or the index
/// does not require a routing.
pub fn check(meta: &IndexMeta) -> Result<(), IndexError> {
    let Placement {
        routing_shards,
        partition,
        ..
    } = meta.settings.placement();
    if partition == 1 {
        return Ok(());
    }
    let name = &meta.name;
    if partition >= routing_shards {
        return Err(IndexError::illegal_argument(format!(
            "routing partition size [{partition}] should be a positive number less than the number of shards \
             [{routing_shards}] for [{name}]"
        )));
    }
    if let Some(join) = meta.mappings.join() {
        let field = join.field;
        let why = format!("cannot create join field [{field}] for the partitioned index [{name}]");
        return Err(IndexError::of(ErrorKind::IllegalStateException, why)
            .wrapped("Failed to parse mapping [_doc]: "));
    }
    if !meta.mappings.routing_required {
        return Err(IndexError::illegal_argument(format!(
            "mapping type [_doc] must have routing required for partitioned index [{name}]"
        )));
    }
    Ok(())
}
