//! The search routes: `/_search` and `/_count` without an index, scroll and point in time, the debugging and
//! query APIs, and the change feed.

use axum::http::Method;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    analyze, async_search, changes, documented, ppl,
    ql::{datasources, direct, explain, settings, stats},
    rank_eval, search, search_shards,
    search_templates::endpoints as templates,
    sql,
    state::AppState,
    term_vectors::endpoints as term_vectors,
};

/// `/_search` and `/_count` without an index, scroll and point in time (ADR 0034), `_analyze` (ADR 0044) and
/// `_validate/query` and `_explain` (ADR 0045), and the change feed (ADR 0074).
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    async_search::api::routes(templates_and_ratings(languages(router)))
        .routes(documented(&[Method::GET], routes!(changes::get)))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(search::all::get, search::all::post),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(search::all::count_get, search::all::count_post),
        ))
        .routes(documented(
            &[Method::GET, Method::POST, Method::DELETE],
            routes!(search::scroll::next, search::scroll::clear),
        ))
        .routes(documented(
            &[Method::GET, Method::POST, Method::DELETE],
            routes!(search::scroll::next_by_id, search::scroll::clear_by_id),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(search_shards::get_all, search_shards::post_all),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(search_shards::get, search_shards::post),
        ))
        .routes(documented(&[Method::POST], routes!(search::pit::create)))
        .routes(documented(
            &[Method::GET, Method::DELETE],
            routes!(search::pit::list, search::pit::delete_all),
        ))
        .routes(documented(&[Method::DELETE], routes!(search::pit::delete)))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(analyze::get_all, analyze::post_all),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(analyze::get, analyze::post),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(search::validate::get_all, search::validate::post_all),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(search::validate::get, search::validate::post),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(search::explain::get, search::explain::post),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(term_vectors::get, term_vectors::post),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(term_vectors::get_named, term_vectors::post_named),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(term_vectors::get_several, term_vectors::post_several),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(term_vectors::get_several_in, term_vectors::post_several_in),
        ))
}

/// Search templates (ADR 0220), and how well searches rank rated documents (ADR 0262).
fn templates_and_ratings(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(templates::search_all_get, templates::search_all),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(templates::search_get, templates::search),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(templates::msearch_all_get, templates::msearch_all),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(templates::msearch_get, templates::msearch),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(rank_eval::every_get, rank_eval::every),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(rank_eval::some_get, rank_eval::some),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(templates::render_get, templates::render),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(templates::render_stored_get, templates::render_stored),
        ))
}

/// SQL and PPL, and the data sources of PPL (ADR 0513).
fn languages(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(sql::get, sql::post),
        ))
        .routes(documented(&[Method::POST], routes!(sql::close)))
        .routes(documented(&[Method::POST], routes!(ppl::post)))
        .routes(documented(&[Method::POST], routes!(explain::sql)))
        .routes(documented(&[Method::POST], routes!(explain::ppl)))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(stats::sql, stats::post_sql),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(stats::ppl, stats::post_ppl),
        ))
        .routes(documented(&[Method::PUT], routes!(settings::put)))
        .routes(documented(
            &[Method::GET, Method::POST, Method::PUT, Method::PATCH],
            routes!(
                datasources::list,
                datasources::create,
                datasources::replace,
                datasources::change
            ),
        ))
        .routes(documented(&[Method::POST], routes!(direct::query)))
        .routes(documented(
            &[Method::GET, Method::POST, Method::DELETE],
            routes!(direct::read, direct::create, direct::delete),
        ))
        .routes(documented(
            &[Method::GET, Method::DELETE],
            routes!(datasources::get, datasources::delete),
        ))
}
