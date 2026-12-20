//! Edgewit HTTP server: the axum router shared by the binary and the integration tests (ADR 0001).

pub mod active_shards;
pub mod aliases;
pub mod analyze;
pub mod bulk;
pub mod cat;
pub mod cluster;
pub mod cluster_settings;
pub mod cluster_state;
pub mod component_templates;
pub mod config;
pub mod contexts;
pub mod delete_by_query;
pub mod documents;
pub mod error;
pub mod explain;
pub mod field_caps;
pub mod filter_path;
pub mod global_state;
pub mod health;
pub mod indices;
pub mod info;
pub mod ingest;
pub mod ism;
pub mod limits;
pub mod logging;
pub mod maintenance;
pub mod mappings;
pub mod mget;
pub mod msearch;
pub mod node;
pub mod nodes;
pub mod nodes_stats;
pub mod open_close;
pub mod openapi;
pub mod params;
pub mod pending_tasks;
pub mod plugins;
pub mod ppl;
pub mod preference;
mod ql;
pub mod recovery;
pub mod refresh;
pub mod reindex;
pub mod render;
pub mod repository_cleanup;
pub mod repository_verify;
pub mod reroute;
pub mod resolve;
pub mod restore;
pub mod rollover;
pub mod rollups;
pub mod search;
mod search_routes;
pub mod secret_file;
pub mod security;
mod serve;
pub mod settings;
pub mod shutdown;
pub mod snapshot_clone;
pub mod snapshot_create;
pub mod snapshot_status;
pub mod snapshots;
pub mod sql;
pub mod state;
pub mod stats;
pub mod tasks;
pub mod templates;
pub mod tls;
pub mod update;
pub mod update_by_query;
pub mod voting;

pub use serve::{Connections, serve, serve_limited, serve_tls};

use std::sync::Arc;

use axum::{
    Router,
    extract::DefaultBodyLimit,
    http::{Method, Uri},
    routing::{MethodRouter, get},
};
use edgewit_core::engine::Engine;
use utoipa::OpenApi;
use utoipa_axum::{
    router::{OpenApiRouter, UtoipaMethodRouter},
    routes,
};

use crate::state::AppState;

/// The router with every route Edgewit serves, and the structured-error fallbacks (ADR 0002), for a node with the
/// default identity ([`node::Node::default`]).
pub fn app(engine: Arc<Engine>) -> Router {
    app_with(engine, Arc::new(node::Node::default()))
}

/// The router for the node `node`. Handlers reach the engine, its catalog and the node as axum state (ADR 0005,
/// 0006, 0019).
pub fn app_with(engine: Arc<Engine>, node: Arc<node::Node>) -> Router {
    app_in_cluster(engine, node, None)
}

/// The router for the node `node`, a member of `cluster` when it is set (ADR 0022): this node's own API, which
/// [`cluster::route`] coordinates over the cluster.
pub fn app_in_cluster(
    engine: Arc<Engine>,
    node: Arc<node::Node>,
    cluster: Option<Arc<cluster::Cluster>>,
) -> Router {
    let standalone = cluster.is_none();
    let router = Router::from(documented_routes())
        .route(
            "/_edgewit/docs/{*file}",
            only(&[Method::GET], get(openapi::asset)),
        )
        .fallback(error::no_handler)
        // `limits::limit_body` replaces axum's 2 MB default with `limits.max_body_bytes`.
        .layer(DefaultBodyLimit::disable())
        .with_state(AppState {
            engine,
            tasks: Arc::new(tasks::Tasks::new(&node.id)),
            node,
            cluster,
            contexts: Arc::default(),
        });
    // In a cluster, the coordinating node's public router filters ([`cluster::route::router`]).
    if standalone {
        filter_path::layer(router)
    } else {
        router
    }
}

/// `_flush`, `_forcemerge`, `_cache/clear`, `_close`, `_open` and component templates.
fn maintenance_routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(maintenance::flush_all),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(maintenance::flush),
        ))
        .routes(documented(
            &[Method::POST],
            routes!(maintenance::force_merge_all),
        ))
        .routes(documented(
            &[Method::POST],
            routes!(maintenance::force_merge),
        ))
        .routes(documented(
            &[Method::POST],
            routes!(maintenance::clear_cache_all),
        ))
        .routes(documented(
            &[Method::POST],
            routes!(maintenance::clear_cache),
        ))
        .routes(documented(&[Method::POST], routes!(open_close::close)))
        .routes(documented(&[Method::POST], routes!(open_close::open)))
        .routes(documented(
            &[
                Method::PUT,
                Method::POST,
                Method::GET,
                Method::HEAD,
                Method::DELETE,
            ],
            routes!(
                component_templates::put,
                component_templates::get,
                component_templates::head,
                component_templates::delete
            ),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(component_templates::get_all),
        ))
        .routes(documented(
            &[Method::PUT, Method::GET, Method::DELETE],
            routes!(ingest::put, ingest::get, ingest::delete),
        ))
        .routes(documented(&[Method::GET], routes!(ingest::get_all)))
        .routes(documented(&[Method::GET], routes!(ingest::grok_patterns)))
        .routes(documented(
            &[Method::POST, Method::GET],
            routes!(ingest::simulate::stored),
        ))
        .routes(documented(
            &[Method::POST, Method::GET],
            routes!(ingest::simulate::inline),
        ))
}

/// The routes listed in the `OpenAPI` document (ADR 0004). Each `allowed` list matches its handler's `#[utoipa::path]`.
fn documented_routes() -> OpenApiRouter<AppState> {
    let base = OpenApiRouter::with_openapi(openapi::ApiDoc::openapi());
    copy_routes(cluster_routes(alias_and_plugin_routes(routes(base))))
        .routes(documented(
            &[Method::GET, Method::HEAD],
            routes!(info::root),
        ))
        .routes(documented(&[Method::GET], routes!(health::health)))
        .routes(documented(&[Method::GET], routes!(health::health_of)))
        .routes(documented(&[Method::GET], routes!(recovery::all)))
        .routes(documented(&[Method::GET], routes!(recovery::some)))
        .routes(documented(
            &[Method::GET, Method::HEAD, Method::PUT, Method::DELETE],
            routes!(
                indices::get,
                indices::head,
                indices::create,
                indices::delete
            ),
        ))
        .routes(documented(
            &[Method::GET, Method::PUT],
            routes!(mappings::get, mappings::put),
        ))
        .routes(documented(&[Method::GET], routes!(mappings::get_all)))
        .routes(documented(
            &[Method::GET, Method::PUT],
            routes!(settings::get, settings::put),
        ))
        .routes(documented(&[Method::GET], routes!(settings::get_named)))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(field_caps::get_all, field_caps::post_all),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(field_caps::get, field_caps::post),
        ))
        .routes(documented(
            &[
                Method::GET,
                Method::HEAD,
                Method::PUT,
                Method::POST,
                Method::DELETE,
            ],
            routes!(
                documents::read::get,
                documents::read::head,
                documents::put,
                documents::post,
                documents::delete
            ),
        ))
        .routes(documented(
            &[Method::POST],
            routes!(documents::post_auto_id),
        ))
        .routes(documented(
            &[Method::PUT, Method::POST],
            routes!(documents::create_put, documents::create_post),
        ))
        .routes(documented(&[Method::POST], routes!(update::update)))
        .routes(documented(
            &[Method::PUT, Method::POST],
            routes!(bulk::put_all, bulk::post_all),
        ))
        .routes(documented(
            &[Method::PUT, Method::POST],
            routes!(bulk::put, bulk::post),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(refresh::get_all, refresh::post_all),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(refresh::get, refresh::post),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(search::get, search::post),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(search::count_get, search::count_post),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(msearch::get_all, msearch::post_all),
        ))
        .routes(documented(&[Method::GET], routes!(stats::all)))
        .routes(documented(&[Method::GET], routes!(stats::all_metric)))
        .routes(documented(&[Method::GET], routes!(stats::index)))
        .routes(documented(&[Method::GET], routes!(stats::index_metric)))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(msearch::get, msearch::post),
        ))
        .routes(documented(&[Method::GET], routes!(openapi::document)))
        .routes(documented(&[Method::GET], routes!(openapi::docs)))
}

/// The maintenance and search routes.
fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    search_routes::routes(maintenance_routes(router))
}

/// The APIs that copy or rewrite documents in bulk: by query, `_reindex`, snapshots and their repositories, restore.
fn copy_routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::POST], routes!(delete_by_query::post)))
        .routes(documented(&[Method::POST], routes!(update_by_query::post)))
        .routes(documented(&[Method::POST], routes!(reindex::post)))
        .routes(documented(&[Method::GET], routes!(tasks::api::list)))
        .routes(documented(&[Method::GET], routes!(tasks::api::get)))
        .routes(documented(&[Method::POST], routes!(tasks::api::cancel_all)))
        .routes(documented(&[Method::POST], routes!(tasks::api::cancel)))
        .routes(documented(&[Method::GET], routes!(snapshots::get_all)))
        .routes(documented(
            &[Method::DELETE, Method::GET, Method::POST, Method::PUT],
            routes!(
                snapshots::get,
                snapshots::put,
                snapshots::post,
                snapshots::delete
            ),
        ))
        .routes(documented(
            &[Method::DELETE, Method::GET, Method::POST, Method::PUT],
            routes!(
                snapshots::get_snapshots,
                snapshot_create::create,
                snapshot_create::create_post,
                snapshots::delete_snapshot
            ),
        ))
        .routes(documented(&[Method::POST], routes!(restore::post)))
        .routes(documented(
            &[Method::POST],
            routes!(repository_cleanup::cleanup),
        ))
        .routes(documented(
            &[Method::POST],
            routes!(repository_verify::verify),
        ))
        .routes(documented(&[Method::PUT], routes!(snapshot_clone::clone)))
        .routes(documented(&[Method::GET], routes!(snapshot_status::status)))
        .routes(documented(
            &[Method::GET],
            routes!(snapshot_status::running_in),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(snapshot_status::running),
        ))
}

/// The cluster and node APIs (ADR 0019), the `_cat` APIs, and multi-get.
fn cluster_routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    cat::routes::routes(router)
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(explain::explain, explain::explain_post),
        ))
        .routes(documented(&[Method::POST], routes!(reroute::reroute)))
        .routes(documented(
            &[Method::GET],
            routes!(pending_tasks::pending_tasks),
        ))
        .routes(documented(
            &[Method::GET, Method::PUT],
            routes!(cluster_settings::get, cluster_settings::put),
        ))
        .routes(documented(&[Method::GET], routes!(cluster_state::all)))
        .routes(documented(&[Method::GET], routes!(cluster_state::metric)))
        .routes(documented(
            &[Method::GET],
            routes!(cluster_state::metric_index),
        ))
        .routes(documented(
            &[Method::POST, Method::DELETE],
            routes!(voting::add, voting::clear),
        ))
        .routes(documented(&[Method::GET], routes!(nodes::all)))
        .routes(documented(&[Method::GET], routes!(nodes::one)))
        .routes(documented(&[Method::GET], routes!(nodes::with_metrics)))
        .routes(documented(&[Method::GET], routes!(nodes_stats::all)))
        .routes(documented(&[Method::GET], routes!(nodes_stats::metric)))
        .routes(documented(
            &[Method::GET],
            routes!(nodes_stats::index_metric),
        ))
        .routes(documented(&[Method::GET], routes!(nodes_stats::node)))
        .routes(documented(
            &[Method::GET],
            routes!(nodes_stats::node_metric),
        ))
        .routes(documented(
            &[Method::GET],
            routes!(nodes_stats::node_index_metric),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(mget::get_all, mget::post_all),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(mget::get, mget::post),
        ))
}

/// The template (T-149), rollover (T-150) and alias routes (T-147), and the plugin routes (`_plugins/…`).
fn alias_and_plugin_routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[
                Method::GET,
                Method::HEAD,
                Method::PUT,
                Method::POST,
                Method::DELETE,
            ],
            routes!(
                templates::get,
                templates::head,
                templates::put,
                templates::post,
                templates::delete
            ),
        ))
        .routes(documented(&[Method::GET], routes!(templates::get_all)))
        .routes(documented(&[Method::GET], routes!(templates::legacy)))
        .routes(documented(&[Method::GET], routes!(resolve::get)))
        .routes(documented(&[Method::POST], routes!(rollover::post)))
        .routes(documented(&[Method::POST], routes!(rollover::post_named)))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(aliases::get_aliases, aliases::update),
        ))
        .routes(documented(
            &[
                Method::GET,
                Method::HEAD,
                Method::PUT,
                Method::POST,
                Method::DELETE,
            ],
            routes!(
                aliases::get,
                aliases::head,
                aliases::put,
                aliases::post,
                aliases::delete
            ),
        ))
        .routes(documented(&[Method::GET], routes!(aliases::get_all)))
        .routes(documented(
            &[Method::GET, Method::HEAD],
            routes!(aliases::get_named, aliases::head_named),
        ))
        .routes(documented(&[Method::GET], routes!(aliases::get_of_index)))
        .routes(documented(&[Method::GET], routes!(rollups::list)))
        .routes(documented(
            &[Method::GET, Method::PUT, Method::DELETE],
            routes!(rollups::get, rollups::put, rollups::delete),
        ))
        .routes(documented(&[Method::POST], routes!(rollups::start)))
        .routes(documented(&[Method::POST], routes!(rollups::stop)))
        .routes(documented(&[Method::GET], routes!(rollups::explain)))
        .routes(documented(&[Method::GET], routes!(ism::list_policies)))
        .routes(documented(
            &[Method::GET, Method::PUT, Method::DELETE],
            routes!(ism::get_policy, ism::put_policy, ism::delete_policy),
        ))
        .routes(documented(&[Method::POST], routes!(ism::add)))
        .routes(documented(&[Method::POST], routes!(ism::remove)))
        .routes(documented(&[Method::GET], routes!(ism::explain_all)))
        .routes(documented(&[Method::GET], routes!(ism::explain)))
}

/// A documented route that answers any method but `allowed` with the structured 405.
pub(crate) fn documented(
    allowed: &'static [Method],
    (schemas, paths, router): UtoipaMethodRouter<AppState>,
) -> UtoipaMethodRouter<AppState> {
    (schemas, paths, only(allowed, router))
}

/// `router`, with a 405 listing exactly `allowed` for any other method. The list comes from here, not from axum's
/// `Allow` header, which adds `HEAD` to every `GET` route.
fn only(allowed: &'static [Method], router: MethodRouter<AppState>) -> MethodRouter<AppState> {
    router.fallback(move |method: Method, uri: Uri| async move {
        error::method_not_allowed(allowed, &method, &uri)
    })
}
