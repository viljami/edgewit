//! What the names in an alias action reach.

use std::collections::BTreeMap;

use rstest::rstest;

use super::*;
use crate::{catalog::Indices, data_stream::Backing, settings::HIDDEN};

/// The index `log-i` with the alias `log-old`, and the streams `log-a` (with the alias `log-all`) and `log-b`.
fn indices() -> Indices {
    let mut metas = vec![IndexMeta::new("log-i").unwrap()];
    metas[0].aliases = BTreeMap::from([("log-old".to_owned(), Alias::default())]);
    for (stream, number) in [("log-a", 1), ("log-a", 2), ("log-b", 1)] {
        let mut meta = IndexMeta::new(&format!(".ds-{stream}-{number:06}")).unwrap();
        meta.data_stream = Some(Backing {
            stream: stream.to_owned(),
            timestamp_field: "@timestamp".to_owned(),
            aliases: BTreeMap::new(),
        });
        if stream == "log-a" {
            meta.give("log-all", &Alias::default());
        }
        meta.settings
            .without_effect
            .insert(HIDDEN.to_owned(), "true".to_owned());
        metas.push(meta);
    }
    let named = metas.into_iter().map(|meta| (meta.name.clone(), meta));
    named.collect()
}

#[rstest]
#[case::index("log-i", "log-i", "", "")]
#[case::stream("log-a", "", "log-a", "")]
#[case::both("log-b,log-i", "log-i", "log-b", "")]
#[case::alias("log-old", "log-i", "", "")]
#[case::wildcard("log-*", "log-i", "", "log-a,log-b")]
#[case::wildcard_for_streams("log-a*", "", "", "log-a")]
#[case::everything("_all", "log-i", "", "log-a,log-b")]
#[case::without_an_index("log-*,-log-i", "", "", "log-a,log-b")]
#[case::without_a_stream("log-*,-log-a*", "log-i", "", "log-b")]
#[case::without_a_named_stream("log-b,log-*,-log-b", "log-i", "", "log-a")]
#[case::an_alias_stands_for_nothing_excluded("log-i*,-log-old", "log-i", "", "")]
#[case::a_named_alias_stays("log-old,log-*,-log-i", "log-i", "", "log-a,log-b")]
#[case::a_named_alias_goes("log-old,log-a*,-log-old", "", "", "log-a")]
#[case::backing_index(".ds-log-a-000001", ".ds-log-a-000001", "", "")]
#[case::backing_indices(".ds-log-a-*", ".ds-log-a-000001,.ds-log-a-000002", "", "")]
fn names_reach_indices_and_streams(
    #[case] expr: &str,
    #[case] indices: &str,
    #[case] streams: &str,
    #[case] matched: &str,
) {
    let list = |names: &str| {
        let names = names.split(',').filter(|name| !name.is_empty());
        names.map(str::to_owned).collect()
    };
    let expected = Targets {
        indices: list(indices),
        streams: list(streams),
        matched: list(matched),
        unmatched: None,
    };
    let found = targets(&self::indices(), expr).unwrap();
    assert_eq!(found, expected);
}

#[rstest]
#[case::with_aliases("log-a", Some(".ds-log-a-000001,.ds-log-a-000002"))]
#[case::without("log-b", None)]
#[case::missing("log-c", None)]
#[case::wildcard("log-*", Some(".ds-log-a-000001,.ds-log-a-000002,log-i"))]
fn a_stream_is_shown_when_it_has_aliases(#[case] expr: &str, #[case] expected: Option<&str>) {
    let found = shown(&indices(), expr);
    let missing = |error: IndexError| assert_eq!(error.reason, format!("no such index [{expr}]"));
    let found = found.map(|names| names.join(",")).map_err(missing).ok();
    assert_eq!(found.as_deref(), expected);
}

#[test]
fn the_next_backing_index_gets_the_aliases_of_its_stream() {
    let indices = indices();
    let mut next = indices[".ds-log-a-000001"].clone();
    next.aliases.clear();
    let backing = next.data_stream.as_mut().unwrap();
    backing.aliases.clear();

    hand_on(&indices, &mut next);

    let given = BTreeMap::from([("log-all".to_owned(), Alias::default())]);
    assert_eq!(next.data_stream.unwrap().aliases, given);
    assert_eq!(next.aliases, given);
}
