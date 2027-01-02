//! How a command reads in the log and among the pending tasks.

use std::fmt;

use super::Command;

impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bootstrap { cluster_uuid } => write!(f, "bootstrap {cluster_uuid}"),
            Self::Join(member) => write!(f, "join {} ({})", member.name, member.id),
            Self::Live(live) | Self::LiveAt { live, .. } => write!(f, "live {}", live.len()),
            Self::Tick(at) => write!(f, "tick {at}"),
            Self::Metadata(metadata) => write!(f, "metadata, {} indices", metadata.indices.len()),
            Self::MetadataDiff(diff) => write!(
                f,
                "metadata diff, {} files and {} indices",
                diff.files.len(),
                diff.indices.len()
            ),
            Self::InSync(copy) => write!(
                f,
                "in sync [{}][{}] on {}",
                copy.uuid, copy.shard, copy.node
            ),
            Self::Stale(copy) => {
                write!(f, "stale [{}][{}] on {}", copy.uuid, copy.shard, copy.node)
            }
            Self::Disk(disks) => write!(f, "disk usage of {} nodes", disks.len()),
            Self::Remove(node) => write!(f, "remove {node}"),
            Self::Exclude(nodes) => write!(f, "exclude {} from voting", nodes.len()),
            Self::Reroute(commands) => write!(f, "reroute, {} commands", commands.len()),
            Self::Restore(restore) => write!(f, "restore {} indices", restore.indices.len()),
        }
    }
}
