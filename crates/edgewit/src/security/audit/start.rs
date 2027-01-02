//! Starting the audit log as the node is configured.

use edgewit_security::audit::{AuditConfig, Node};

use super::{Auditor, sink};
use crate::config::{Config, security::AuditType};

/// The auditor of `node` with the audit configuration `audit`, writing to the sink that `config` names; `internal_opensearch` writes through
/// `api`, this node's API without the security layer.
///
/// # Errors
///
/// The sink's TLS files cannot be read, or its webhook URL is not one.
pub fn start(
    config: &Config,
    audit: AuditConfig,
    node: &crate::node::Node,
    api: &axum::Router,
) -> Result<Auditor, String> {
    let settings = &config.security.audit;
    let address = node.publish_address().ip().to_string();
    let node = Node {
        id: node.id.clone(),
        name: node.name.clone(),
        host_address: address.clone(),
        host_name: address,
        cluster_name: node.cluster_name.clone(),
    };
    let index = (settings.kind == AuditType::InternalOpensearch).then(|| settings.index.clone());
    let target = match settings.kind {
        AuditType::None => None,
        AuditType::Debug => Some(sink::Target::Debug),
        AuditType::Log4j => Some(sink::Target::Log4j),
        AuditType::InternalOpensearch => Some(sink::Target::Index {
            pattern: settings.index.clone(),
            api: api.clone(),
        }),
        AuditType::ExternalOpensearch => Some(sink::Target::External {
            pattern: settings.index.clone(),
            external: sink::external::External::new(settings)?,
        }),
        AuditType::Webhook => Some(sink::Target::Webhook(sink::webhook::Webhook::new(
            settings,
        )?)),
    };
    Ok(Auditor::new(audit, node, target.map(sink::spawn))
        .with_index(index)
        .with_external_config(config.audited.clone()))
}
