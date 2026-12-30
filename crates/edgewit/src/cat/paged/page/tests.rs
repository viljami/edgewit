use rstest::rstest;

use super::*;

/// An index of `shards` shards with a replica each, made at `created`.
fn index(name: &str, created: u64, shards: u32) -> IndexMeta {
    let mut meta = IndexMeta::new(name).unwrap();
    meta.creation_date = created;
    meta.settings.number_of_shards = shards;
    meta.settings.number_of_replicas = 1;
    meta
}

fn page(size: usize, descending: bool, next: &Next, of: Of) -> Page {
    let token = next.0.as_deref();
    Page {
        size,
        descending,
        after: token.map(|token| Last::read(of, token).unwrap()),
    }
}

/// The pages of indices of `size`, to the last.
fn walked(size: usize, descending: bool, metas: &[IndexMeta]) -> Vec<Vec<String>> {
    let mut pages = Vec::new();
    let mut next = Next(None);
    loop {
        let (indices, after) = page(size, descending, &next, Of::Indices).indices(metas.to_vec());
        pages.push(indices.into_iter().map(|meta| meta.name).collect());
        next = after;
        if next.0.is_none() {
            return pages;
        }
    }
}

#[rstest]
#[case::oldest_first(2, false, &["b c", "d a", "e"])]
#[case::newest_first(2, true, &["e a", "d c", "b"])]
#[case::all_in_one(5, false, &["b c d a e"])]
#[case::one_each(1, true, &["e", "a", "d", "c", "b"])]
fn indices_go_by_age_then_name(
    #[case] size: usize,
    #[case] descending: bool,
    #[case] expected: &[&str],
) {
    let metas = [("a", 3), ("b", 1), ("c", 2), ("d", 2), ("e", 4)];
    let metas = metas.map(|(name, created)| index(name, created, 1));
    let pages = walked(size, descending, &metas);
    let pages: Vec<String> = pages.iter().map(|names| names.join(" ")).collect();
    assert_eq!(pages, expected);
}

/// The pages of shards of `size` copies, to the last. `change` alters the indices after the first page.
fn shards(
    size: usize,
    descending: bool,
    mut metas: Vec<IndexMeta>,
    change: fn(&mut Vec<IndexMeta>),
) -> Vec<String> {
    let mut pages = Vec::new();
    let mut next = Next(None);
    loop {
        let page = page(size, descending, &next, Of::Shards);
        let (listed, after) = page.shards(metas.clone(), |_| true).unwrap();
        let listed = listed
            .iter()
            .map(|(meta, shard)| format!("{}{shard}", meta.name));
        pages.push(listed.collect::<Vec<_>>().join(" "));
        next = after;
        if pages.len() == 1 {
            change(&mut metas);
        }
        if next.0.is_none() {
            return pages;
        }
    }
}

fn nothing(_: &mut Vec<IndexMeta>) {}

fn first_goes(metas: &mut Vec<IndexMeta>) {
    metas.remove(0);
}

fn first_is_made_again(metas: &mut Vec<IndexMeta>) {
    let mut meta = metas.remove(0);
    meta.creation_date = 9;
    metas.push(meta);
}

#[rstest]
#[case::two_shards(4, false, nothing, &["a0 a1", "a2 b0", "b1"])]
#[case::a_copy_that_does_not_fit(5, false, nothing, &["a0 a1", "a2 b0", "b1"])]
#[case::newest_first(4, true, nothing, &["b0 b1", "a0 a1", "a2"])]
#[case::all_in_one(10, false, nothing, &["a0 a1 a2 b0 b1"])]
#[case::ends_with_an_index(6, false, nothing, &["a0 a1 a2", "b0 b1"])]
#[case::the_index_goes(4, false, first_goes, &["a0 a1", "b0 b1"])]
#[case::the_index_is_made_again(
    4, false, first_is_made_again, &["a0 a1", "b0 b1", "a0 a1", "a2"]
)]
fn shards_of_an_index_go_on_where_the_page_ended(
    #[case] size: usize,
    #[case] descending: bool,
    #[case] change: fn(&mut Vec<IndexMeta>),
    #[case] expected: &[&str],
) {
    let metas = vec![index("a", 1, 3), index("b", 2, 2)];
    assert_eq!(shards(size, descending, metas, change), expected);
}

#[test]
fn a_shard_with_more_copies_than_a_page_is_refused() {
    let page = page(1, false, &Next(None), Of::Shards);
    let error = page.shards(vec![index("a", 1, 1)], |_| true).unwrap_err();
    assert!(
        error
            .reason()
            .starts_with("size value should be greater than the replica count")
    );
}

#[test]
fn tokens_are_those_of_opensearch() {
    let meta = index("hy1", 1_798_272_200_050, 3);
    assert_eq!(Last::of(&meta, None).token(), "MTc5ODI3MjIwMDA1MHxoeTE=");
    let token = Last::of(&meta, Some(2)).token();
    assert_eq!(BASE64.decode(&token).unwrap(), b"2|1798272200050|hy1");
    assert_eq!(
        Last::read(Of::Shards, &token),
        Some(Last::of(&meta, Some(2)))
    );
}

#[rstest]
#[case::indices(Of::Indices, "", Some((500, false)))]
#[case::shards(Of::Shards, "", Some((2000, false)))]
#[case::most_indices(Of::Indices, "size=5000&sort=desc", Some((5000, true)))]
#[case::too_many_indices(Of::Indices, "size=5001", None)]
#[case::fewest_shards(Of::Shards, "size=2000&sort=asc", Some((2000, false)))]
#[case::too_few_shards(Of::Shards, "size=1999", None)]
#[case::most_shards(Of::Shards, "size=20000", Some((20_000, false)))]
#[case::too_many_shards(Of::Shards, "size=20001", None)]
#[case::one(Of::Indices, "size=1", Some((1, false)))]
#[case::none(Of::Indices, "size=0", None)]
#[case::first_day_of_1970(Of::Indices, "next_token=MHx4", None)]
fn sizes_have_limits(#[case] of: Of, #[case] query: &str, #[case] expected: Option<(usize, bool)>) {
    let pairs = query.split('&').filter_map(|pair| pair.split_once('='));
    let query: Vec<_> = pairs
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    let page = Page::read(of, &query).ok();
    assert_eq!(page.map(|page| (page.size, page.descending)), expected);
}
