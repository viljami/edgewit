use std::sync::{Arc, Mutex};

use super::{Watch, Watcher, Watchers, Write};
use crate::{
    error::IndexError,
    mapping::Mappings,
    shard::{Change, Outcome, Shard},
};

/// What a watcher saw: index, shard, id, before, after, outcome, version.
type Line = (
    String,
    u32,
    String,
    Option<String>,
    Option<String>,
    Outcome,
    u64,
);

#[derive(Debug, Default)]
struct Recorder {
    watched: &'static str,
    seen: Mutex<Vec<Line>>,
}

impl Watcher for Recorder {
    fn watches(&self, index: &str) -> bool {
        index == self.watched
    }

    fn written(&self, write: &Write<'_>) {
        self.seen.lock().unwrap().push((
            write.index.to_owned(),
            write.shard,
            write.id.to_owned(),
            write.before.map(str::to_owned),
            write.after.map(str::to_owned),
            write.outcome,
            write.version,
        ));
    }
}

fn shard(dir: &std::path::Path, index: &str, recorder: &Arc<Recorder>) -> Shard {
    let watchers = Watchers::default();
    watchers.set(Arc::clone(recorder) as Arc<dyn Watcher>);
    Shard::open(dir, 15 << 20, &Mappings::default())
        .unwrap()
        .with_number(3)
        .with_watch(Watch::new(index, watchers))
}

fn line(
    id: &str,
    before: Option<&str>,
    after: Option<&str>,
    outcome: Outcome,
    version: u64,
) -> Line {
    (
        "logs".to_owned(),
        3,
        id.to_owned(),
        before.map(str::to_owned),
        after.map(str::to_owned),
        outcome,
        version,
    )
}

#[test]
fn a_watched_index_shows_each_write_with_its_sources() {
    let dir = tempfile::tempdir().unwrap();
    let recorder = Arc::new(Recorder {
        watched: "logs",
        ..Recorder::default()
    });
    let shard = shard(dir.path(), "logs", &recorder);
    shard
        .write("1", |_| Ok(Change::Index(r#"{"a":1}"#.to_owned())))
        .unwrap();
    shard
        .write("1", |_| Ok(Change::Index(r#"{"a":2}"#.to_owned())))
        .unwrap();
    shard.write("1", |_| Ok(Change::Noop)).unwrap();
    shard.write("2", |_| Ok(Change::Delete)).unwrap();
    let refused = shard.write("1", |_| Err(IndexError::not_found("logs")));
    assert_eq!(refused.unwrap_err(), IndexError::not_found("logs"));
    shard.write("1", |_| Ok(Change::Delete)).unwrap();
    assert_eq!(
        *recorder.seen.lock().unwrap(),
        [
            line("1", None, Some(r#"{"a":1}"#), Outcome::Created, 1),
            line(
                "1",
                Some(r#"{"a":1}"#),
                Some(r#"{"a":2}"#),
                Outcome::Updated,
                2
            ),
            line("1", Some(r#"{"a":2}"#), None, Outcome::Deleted, 3),
        ]
    );
}

#[test]
fn writes_in_one_batch_see_the_state_the_earlier_ones_left() {
    let dir = tempfile::tempdir().unwrap();
    let recorder = Arc::new(Recorder {
        watched: "logs",
        ..Recorder::default()
    });
    let shard = shard(dir.path(), "logs", &recorder);
    let results = shard.write_batch(vec![
        (
            "1".to_owned(),
            Box::new(|_: Option<&_>| Ok(Change::Index("{}".to_owned()))),
        ),
        (
            "1".to_owned(),
            Box::new(|_: Option<&_>| Ok(Change::Index("[]".to_owned()))),
        ),
    ]);
    assert!(results.iter().all(Result::is_ok));
    assert_eq!(
        *recorder.seen.lock().unwrap(),
        [
            line("1", None, Some("{}"), Outcome::Created, 1),
            line("1", Some("{}"), Some("[]"), Outcome::Updated, 2),
        ]
    );
}

#[test]
fn an_index_not_watched_shows_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let recorder = Arc::new(Recorder {
        watched: "other",
        ..Recorder::default()
    });
    let shard = shard(dir.path(), "logs", &recorder);
    shard
        .write("1", |_| Ok(Change::Index("{}".to_owned())))
        .unwrap();
    assert!(recorder.seen.lock().unwrap().is_empty());
}
