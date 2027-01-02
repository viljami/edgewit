//! Edgewit server binary: loads the configuration, binds `config.bind` and serves `edgewit::app(engine)` (ADR 0001,
//! 0003). Recovery runs after the bind, so health reports red until it ends (ADR 0006).

use std::{path::Path, process::ExitCode, sync::Arc, time::Duration};

use edgewit_core::{
    analysis::files,
    catalog::Catalog,
    definitions::{self, DefinitionError, Outcome},
    engine::Engine,
};
use edgewit_security::pattern::Patterns;

use tokio::net::TcpListener;

mod background;

/// mimalloc instead of the C library's allocator (ADR 0029, spec C1): it reads the page size at runtime, so one
/// build runs on 4K, 16K (Raspberry Pi 5) and 64K-page kernels, and it ingests about twice as fast with less memory.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// The stack of each runtime thread. Parsers and query trees recurse as deep as a request nests (up to OpenSearch's
/// limits, such as 1000 for SQL), and an overflow aborts the whole server; tokio's default of 2 MiB is not enough
/// for that in every build. Only the pages a thread touches take memory.
const THREAD_STACK: usize = 16 * 1024 * 1024;

fn main() -> ExitCode {
    match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(THREAD_STACK)
        .build()
    {
        Ok(runtime) => runtime.block_on(serve()),
        Err(err) => {
            eprintln!("edgewit: cannot start the runtime: {err}");
            ExitCode::FAILURE
        }
    }
}

/// The indices in `data_dir`, with those the definition files add, once no newer release has written there (ADR 0134).
fn open_catalog(config: &edgewit::config::Config) -> Result<Catalog, String> {
    let unusable = |err: std::io::Error| format!("cannot open data_dir: {err}");
    edgewit::node::claim(&config.data_dir).map_err(unusable)?;
    edgewit::encryption::unlock(config)?;
    // Before the indices, whose analyzers can need them.
    files::read_from(&config.analysis_dir());
    let catalog = Catalog::open(&config.data_dir).map_err(unusable)?;
    if let Some(dir) = &config.index_definitions_dir {
        apply_definitions(&catalog, dir).map_err(|err| err.to_string())?;
    }
    Ok(catalog)
}

async fn serve() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        println!("edgewit {}", edgewit_core::VERSION);
        return ExitCode::SUCCESS;
    }
    let env = std::env::vars_os().map(|(name, value)| {
        (
            name.to_string_lossy().into_owned(),
            value.to_string_lossy().into_owned(),
        )
    });
    let config = match edgewit::config::load(args, env) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("edgewit: {err}");
            return ExitCode::FAILURE;
        }
    };
    edgewit::logging::init(config.log.level);
    let tls = match tls_and_warnings(&config) {
        Ok(tls) => tls,
        Err(err) => {
            eprintln!("edgewit: {err}");
            return ExitCode::FAILURE;
        }
    };
    // Before bind, so a server that cannot persist metadata never accepts a request (ADR 0005).
    let catalog = match open_catalog(&config) {
        Ok(catalog) => Arc::new(catalog),
        Err(err) => {
            eprintln!("edgewit: {err}");
            return ExitCode::FAILURE;
        }
    };
    let node = match edgewit::node::Node::load(&config) {
        Ok(node) => Arc::new(node),
        Err(err) => {
            eprintln!("edgewit: cannot load the node identity from data_dir: {err}");
            return ExitCode::FAILURE;
        }
    };
    let tls = tls.map(|https| {
        node.shows(|certificates| &certificates.http, https.identity);
        https.acceptor
    });
    let writer_memory = usize::try_from(config.writer_memory_mb << 20).unwrap_or(usize::MAX);
    let engine = Arc::new(Engine::new(catalog, &config.data_dir, writer_memory));
    if let Err(err) = edgewit::remote_store::set_up(&engine, &config) {
        eprintln!("edgewit: {err}");
        return ExitCode::FAILURE;
    }
    let clustered = config.discovery.is_cluster();
    let (api, cluster) = if clustered {
        match cluster_api(&config, &engine, &node).await {
            Ok((api, cluster)) => (api, Some(cluster)),
            Err(err) => {
                eprintln!("edgewit: {err}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        (single_node_api(&engine, Arc::clone(&node), &config), None)
    };
    let app = match protect(api, &config, &engine, &node, cluster.as_ref()) {
        Ok(app) => app,
        Err(err) => {
            eprintln!("edgewit: {err}");
            return ExitCode::FAILURE;
        }
    };
    let listener = match TcpListener::bind(config.bind).await {
        Ok(listener) => listener,
        Err(err) => {
            eprintln!("edgewit: cannot bind {}: {err}", config.bind);
            return ExitCode::FAILURE;
        }
    };
    let https = if tls.is_some() { " (https)" } else { "" };
    tracing::info!("listening on {}{https}", config.bind);
    let cluster = cluster.map(|context| Arc::clone(&context.cluster));
    background::spawn(&engine, &node, &config, cluster);
    let app = with_requests_read(app, &config, &node, &engine);
    edgewit::serve_limited(
        listener,
        app,
        tls,
        edgewit::Connections::from(&config.limits).counted_as(edgewit::Counted::Api),
        stop(node),
    )
    .await;
    // Spec §3 D7: commit everything, so the next start replays nothing.
    match tokio::task::spawn_blocking(move || edgewit::remote_store::commit_all(&engine)).await {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(err)) => {
            tracing::error!("committing indices on shutdown failed: {err}");
            ExitCode::FAILURE
        }
        Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
    }
}

/// Resolves when the process is told to stop, and asks the running tasks to: one that waits between two batches would
/// wait on (ADR 0396).
async fn stop(node: Arc<edgewit::node::Node>) {
    edgewit::shutdown::signal().await;
    if let Some(tasks) = node.tasks.get() {
        tasks.cancel(None, |_, _| true);
    }
}

/// The API of a single node, which also runs its ISM and snapshot management policies through it (ADR 0072), its
/// forwarding rules (ADR 0129) and its monitors (ADR 0195).
fn single_node_api(
    engine: &Arc<Engine>,
    node: Arc<edgewit::node::Node>,
    config: &edgewit::config::Config,
) -> axum::Router {
    let ism_every = Duration::from_secs(config.ism.job_interval_secs);
    let source = edgewit::forward::run::Source {
        engine: Arc::clone(engine),
        node: Arc::clone(&node),
        cluster: None,
    };
    let api = edgewit::app_with(Arc::clone(engine), Arc::clone(&node));
    tokio::spawn(edgewit::sm_jobs::scheduler(Arc::clone(engine), api.clone()));
    source.start_jobs(&api);
    tokio::spawn(background::ism_scheduler(
        Arc::clone(engine),
        node,
        api.clone(),
        ism_every,
    ));
    api
}

/// Joins the cluster (ADR 0022) and returns the API that coordinates over it, and the cluster.
async fn cluster_api(
    config: &edgewit::config::Config,
    engine: &Arc<Engine>,
    node: &Arc<edgewit::node::Node>,
) -> Result<(axum::Router, Arc<edgewit::cluster::route::Context>), String> {
    let launched = edgewit::cluster::launch::launch(config, Arc::clone(engine), Arc::clone(node))
        .await
        .map_err(|err| format!("cannot join the cluster: {err}"))?;
    Ok((launched.api, launched.context))
}

/// The TLS acceptor, if `tls.*` is set, after logging the warnings for an API other machines can reach without
/// credentials, or with credentials in cleartext.
fn tls_and_warnings(
    config: &edgewit::config::Config,
) -> Result<Option<edgewit::tls::Https>, String> {
    let tls = edgewit::tls::from_config(&config.tls)?;
    let enabled = config.security.enabled;
    let warnings = [
        edgewit::security::warnings::exposure_warning(enabled, config.bind),
        enabled
            .then(|| edgewit::security::warnings::cleartext_warning(config.bind, tls.is_some()))
            .flatten(),
    ];
    let secret_files = [
        (config.tls.key_file.as_deref(), "tls.key_file"),
        (
            config.transport.tls.key_file.as_deref(),
            "transport.tls.key_file",
        ),
        (config.encryption.key_file.as_deref(), "encryption.key_file"),
        (
            config.security.kerberos.acceptor_keytab_filepath.as_deref(),
            "security.kerberos.acceptor_keytab_filepath",
        ),
        (
            config.encryption.repository_key_file.as_deref(),
            "encryption.repository_key_file",
        ),
        (
            config.encryption.old_key_file.as_deref(),
            "encryption.old_key_file",
        ),
        (
            config.encryption.repository_read_key_file.as_deref(),
            "encryption.repository_read_key_file",
        ),
    ];
    let exposed = secret_files.into_iter().filter_map(|(path, key)| {
        path.and_then(|path| edgewit::secret_file::exposure_warning(path, key))
    });
    for warning in warnings.into_iter().flatten().chain(exposed) {
        tracing::warn!("{warning}");
    }
    Ok(tls)
}

/// `app` behind what reads or changes a request before users and roles are checked.
fn with_requests_read(
    app: axum::Router,
    config: &edgewit::config::Config,
    node: &Arc<edgewit::node::Node>,
    engine: &Arc<Engine>,
) -> axum::Router {
    // Outside users and roles, which check the documents and the models that these ask.
    let app = edgewit::indexed_shapes::layer(app, Arc::clone(node));
    let app = edgewit::neural_queries::layer(
        app,
        Arc::clone(engine),
        edgewit::nodes::neural_stats::Counter::of(node),
    );
    let app = edgewit::spellings::layer(edgewit::wildcards::layer(app));
    let app = edgewit::search_templates::layer(app);
    let app = edgewit::rank_eval::layer(app);
    let app = edgewit::term_vectors::layer(app);
    let app = edgewit::source_param::layer(app);
    // Outside users and roles, whose checks of a `_bulk`'s items read its body.
    let app = edgewit::pressure::layer(app, Arc::clone(&node.pressure));
    let app = edgewit::limits::in_flight::layer(app);
    let app = edgewit::limits::limit_body(app, config.limits.max_body_bytes);
    edgewit::logging::requests::layer(app)
}

/// `api` with the paths of `sidecars` forwarded to them (ADR 0051), and their names.
fn with_sidecars(
    api: axum::Router,
    sidecars: Option<Arc<edgewit::plugins::Sidecars>>,
) -> (axum::Router, Vec<String>) {
    let Some(sidecars) = sidecars else {
        return (api, Vec::new());
    };
    for sidecar in sidecars.sidecars() {
        tracing::info!(
            "sidecar plugin [{}] serves /_plugins/{} at {}",
            sidecar.name,
            sidecar.name,
            sidecar.url
        );
    }
    let names = sidecars.names();
    (edgewit::plugins::layer(api, sidecars), names)
}

/// `api` with the sidecar plugins (ADR 0051), behind users and roles when `security.enabled` is on, as it is by
/// default. The sidecars' paths need their own permissions there. A cluster's searches from other clusters
/// (ADR 0086) are checked with the same roles.
fn protect(
    api: axum::Router,
    config: &edgewit::config::Config,
    engine: &Arc<Engine>,
    node: &edgewit::node::Node,
    cluster: Option<&Arc<edgewit::cluster::route::Context>>,
) -> Result<axum::Router, String> {
    let inner = api.clone();
    let (api, plugins) = with_sidecars(api, edgewit::plugins::Sidecars::new(&config.plugins)?);
    if !config.security.enabled {
        return Ok(api);
    }
    let layer = security_layer(config, (engine, node), plugins, |audit| {
        edgewit::security::audit::start(config, audit, node, &inner)
    })?;
    let _ = node.forwarder.security.set(Arc::clone(&layer));
    if let Some(context) = cluster {
        let _ = context.cluster.security.set(Arc::clone(&layer));
        // The stored security files are the cluster's (ADR 0099).
        let _ = layer.cluster.set(Arc::clone(context));
    }
    Ok(edgewit::security::protect(api, layer))
}

/// Loads users, roles and role mappings (ADR 0032) once `data_dir` exists, before the server accepts a request.
fn security_layer(
    config: &edgewit::config::Config,
    (engine, node): (&Arc<Engine>, &edgewit::node::Node),
    plugins: Vec<String>,
    auditor: impl FnOnce(
        edgewit_security::audit::AuditConfig,
    ) -> Result<edgewit::security::audit::Auditor, String>,
) -> Result<Arc<edgewit::security::Layer>, String> {
    let initial_admin = edgewit::security::initial_admin_password(|name| std::env::var(name).ok());
    let (security_config, store) = edgewit::security::store::load(
        &config.security,
        &config.data_dir,
        initial_admin.as_deref(),
    )
    .map_err(|err| format!("security: {err}"))?;
    let place = edgewit::security::methods::Place {
        config_dir: config.security.config_dir.clone(),
        kerberos: config.security.kerberos.clone(),
        has_client_authority: config.tls.client_ca_file.is_some(),
    };
    let methods = edgewit::security::methods::Methods::load(&store, &place)
        .map_err(|err| format!("security: {err}"))?;
    let users = security_config.internal_users.len();
    let masks = security_config.roles.values().any(|role| {
        role.index_permissions
            .iter()
            .any(|permission| !permission.masked_fields.is_empty())
    });
    if masks && config.security.compliance.salt.is_none() {
        tracing::warn!(
            "security.compliance.salt is not set: field masking hashes with OpenSearch's public default salt"
        );
    }
    let security = Arc::new(
        edgewit_security::Security::new(security_config, config.security.policy()?)
            .with_rules(config.security.rules()?),
    );
    let immutable = &config.security.compliance.immutable_indices;
    if !immutable.is_empty() {
        let immutable = Patterns::new(immutable.iter().map(String::as_str));
        let catalog = engine.catalog();
        catalog.keep_unchanged(move |name| immutable.matches(name));
    }
    tracing::info!("security on: {users} internal users");
    // Audit logging (ADR 0076): audit.yml, or the stored audit configuration, sent where security.audit.type says.
    let audit = edgewit::security::store::load_audit(&config.security, &store)
        .map_err(|err| format!("security: {err}"))?;
    let allowlist = edgewit::security::store::load_allowlist(&config.security, &store)
        .map_err(|err| format!("security: {err}"))?;
    let tenancy = store.stored_tenancy();
    let tenancy = tenancy.map_err(|err| format!("security: the Dashboards settings: {err}"))?;
    Ok(Arc::new(
        edgewit::security::Layer::new(security, Arc::clone(engine), store, &config.security)
            .with_methods(methods, place)
            .on_node(node)
            .with_plugins(plugins)
            .with_allowlist(allowlist)
            .with_tenancy(tenancy.unwrap_or_default())
            .with_tokens(
                edgewit::security::tokens::Tokens::load(
                    &config.data_dir.join(edgewit::security::store::DIR),
                    config.security.api_tokens.settings(),
                )
                .map_err(|err| format!("security.api_tokens: {err}"))?,
            )
            .with_auditor(auditor(audit).map_err(|err| format!("security.audit: {err}"))?),
    ))
}

/// Creates or updates the indices defined by files in `dir`, before the server accepts a request (spec §6).
fn apply_definitions(catalog: &Catalog, dir: &Path) -> Result<(), DefinitionError> {
    let definitions = definitions::read_dir(dir)?;
    for applied in definitions::apply(catalog, &definitions)? {
        let name = &applied.name;
        match applied.outcome {
            Outcome::Created => tracing::info!("index [{name}] created from its definition file"),
            Outcome::Updated => {
                tracing::info!("index [{name}] mappings updated from its definition file");
            }
            Outcome::Unchanged => tracing::debug!("index [{name}] matches its definition file"),
        }
        if applied.settings_ignored {
            tracing::warn!(
                "index [{name}]: the definition file's settings differ from the index's and were not applied; settings are applied only when an index is created"
            );
        }
    }
    Ok(())
}
