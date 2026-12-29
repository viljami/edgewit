use utoipa::openapi::{OpenApi, PathItem};

use super::only_served;

fn paths(document: &OpenApi, is_shown: impl Fn(&PathItem) -> bool) -> Vec<&str> {
    let paths = document.paths.paths.iter();
    paths
        .filter(|(_, item)| is_shown(item))
        .map(|(path, _)| path.as_str())
        .collect()
}

/// A server has every path that the document lists. It holds only what documents the two plugins whose handlers take
/// the paths apart themselves.
#[test]
fn routes_that_are_only_served_keep_their_paths_and_lose_their_documentation() {
    let served = only_served(crate::documented_routes).into_openapi();
    let documented = crate::documented_routes().into_openapi();
    let told = |item: &PathItem| *item != PathItem::default();

    assert_eq!(paths(&served, |_| true), paths(&documented, |_| true));
    let left: Vec<&str> = paths(&served, told)
        .into_iter()
        .filter(|path| !path.contains("_ltr") && !path.contains("_search_relevance"))
        .collect();
    assert_eq!(left, Vec::<&str>::new());
    assert_eq!(paths(&documented, told), paths(&documented, |_| true));
}
