//! Which permission the endpoints of learning to rank need.

use rstest::rstest;

use super::super::{
    Access, classify,
    tests::{cluster, index},
};

#[rstest]
#[case::stores("GET", "/_ltr", cluster(&["cluster:admin/ltr/featurestore/list"]))]
#[case::store("GET", "/_ltr/films", cluster(&["cluster:admin/ltr/featurestore/list"]))]
#[case::store_delete("DELETE", "/_ltr/films", cluster(&["cluster:admin/ltr/featurestore/data"]))]
#[case::element("HEAD", "/_ltr/_feature/f", cluster(&["cluster:admin/ltr/featurestore/list"]))]
#[case::element_of_a_store("GET", "/_ltr/films/_model/m", cluster(&["cluster:admin/ltr/featurestore/list"]))]
#[case::element_write("PUT", "/_ltr/_feature/f", cluster(&["cluster:admin/ltr/featurestore/data"]))]
#[case::element_delete("DELETE", "/_ltr/films/_model/m", cluster(&["cluster:admin/ltr/featurestore/data"]))]
#[case::more_features("POST", "/_ltr/_featureset/s/_addfeatures", cluster(&["cluster:admin/ltr/store/add-features-to-set"]))]
#[case::stored_features("POST", "/_ltr/films/_featureset/s/_addfeatures/f*", cluster(&["cluster:admin/ltr/store/add-features-to-set"]))]
#[case::model_of_a_set("POST", "/_ltr/_featureset/s/_createmodel", cluster(&["cluster:admin/ltr/store/create-model-from-set"]))]
#[case::caches("GET", "/_ltr/_cachestats", cluster(&["cluster:admin/ltr/caches/stats"]))]
#[case::clear("POST", "/_ltr/films/_clearcache", cluster(&["cluster:admin/ltr/caches"]))]
#[case::stats("GET", "/_plugins/_ltr/stats/stores", cluster(&["cluster:admin/ltr/stats"]))]
#[case::store_create("PUT", "/_ltr", index("indices:admin/create", ".ltrstore", false))]
#[case::named_store_create(
    "PUT",
    "/_ltr/films",
    index("indices:admin/create", ".ltrstore_films", false)
)]
fn learning_to_rank_needs_permissions(
    #[case] method: &str,
    #[case] path: &str,
    #[case] expected: Access,
) {
    assert_eq!(classify(method, path), expected);
}
