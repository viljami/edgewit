//! The names under which OpenSearch counts requests, by their method and path.

use std::{collections::HashMap, sync::OnceLock};

use axum::http::Method;

/// Each line is a name, the methods and the path of requests, as the handlers of OpenSearch 3.10.1 and its plugins give
/// them. `{}` is any one part of a path.
const NAMES: &str = include_str!("names.txt");

/// A path and the name of its requests.
type Path = (Vec<&'static str>, &'static str);

/// The name of a request; none for one that OpenSearch does not have, or whose name is not known.
pub(super) fn of(method: &Method, path: &str) -> Option<&'static str> {
    static PATHS: OnceLock<HashMap<(&str, usize), Vec<Path>>> = OnceLock::new();
    let parts: Vec<&str> = parts(path).collect();
    let paths = PATHS.get_or_init(|| read(NAMES));
    let same = paths.get(&(method.as_str(), parts.len()))?.iter();
    // Where one path has a word and another any part, the word is meant.
    let given = |path: &[&str]| -> Option<Vec<bool>> {
        let pairs = path.iter().zip(&parts);
        pairs
            .map(|(part, given)| match *part {
                "{}" => Some(false),
                word => (word == *given).then_some(true),
            })
            .collect()
    };
    same.filter_map(|(path, name)| Some((given(path)?, *name)))
        .max()
        .map(|(_, name)| name)
}

fn parts(path: &str) -> impl Iterator<Item = &str> {
    path.split('/').filter(|part| !part.is_empty())
}

fn read(names: &'static str) -> HashMap<(&'static str, usize), Vec<Path>> {
    let mut paths: HashMap<_, Vec<Path>> = HashMap::new();
    for line in names.lines() {
        let mut words = line.split(' ');
        let (Some(name), Some(methods), Some(path)) = (words.next(), words.next(), words.next())
        else {
            continue;
        };
        let parts: Vec<&str> = parts(path).collect();
        for method in methods.split(',') {
            let same = paths.entry((method, parts.len())).or_default();
            same.push((parts.clone(), name));
        }
    }
    paths
}
