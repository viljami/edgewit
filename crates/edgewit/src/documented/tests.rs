use std::collections::BTreeSet;

use super::bare;

/// A server has every path that the document lists. It holds only what documents the two plugins whose handlers take
/// the paths apart themselves.
#[test]
fn a_server_has_every_documented_path_without_its_documentation() {
    let (rest, routes) = bare(crate::documented_routes);
    let left = rest.into_openapi().paths.paths;
    let whole = crate::documented_routes().into_openapi().paths.paths;

    let served: BTreeSet<&String> = routes.iter().map(|(path, _)| path).collect();
    assert!(left.keys().all(|path| !served.contains(path)));
    let all: BTreeSet<&String> = served.into_iter().chain(left.keys()).collect();
    assert_eq!(all, whole.keys().collect());
    let others = left
        .keys()
        .filter(|path| !path.contains("_ltr") && !path.contains("_search_relevance"));
    assert_eq!(others.collect::<Vec<_>>(), Vec::<&String>::new());
}
