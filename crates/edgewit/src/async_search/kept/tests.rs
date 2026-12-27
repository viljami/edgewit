use std::fs;

use rstest::{fixture, rstest};
use serde_json::json;
use tempfile::TempDir;

use super::{About, DIR, Kept, Outcome};
use crate::async_search::Owner;

const NOW: i64 = 1_000;

#[fixture]
fn data() -> TempDir {
    tempfile::tempdir().expect("a directory")
}

fn load(data: &TempDir) -> Kept {
    Kept::load(data.path()).expect("the kept results")
}

fn until(expires: i64) -> About {
    About {
        started: 5,
        expires,
        owner: Owner(Some(vec!["ops".to_owned()])),
    }
}

fn result() -> Outcome {
    Outcome::Response(json!({"took": 3, "hits": {"hits": []}}))
}

/// A directory with the results `short`, which expires at [`NOW`], and `long`, which expires after it.
fn two(data: &TempDir) -> Kept {
    let kept = load(data);
    kept.insert("short", until(NOW), result()).expect("short");
    kept.insert("long", until(NOW + 1), result()).expect("long");
    kept
}

#[rstest]
#[case::a_result(result())]
#[case::an_error(Outcome::Error(json!({"type": "x"})))]
fn a_result_outlives_the_node(data: TempDir, #[case] outcome: Outcome) {
    load(&data)
        .insert("one", until(NOW), outcome.clone())
        .expect("kept");

    let kept = load(&data);

    assert_eq!(kept.about("one"), Some(until(NOW)));
    assert_eq!(kept.read("one").expect("read"), Some((until(NOW), outcome)));
}

#[rstest]
fn an_unknown_result_is_none(data: TempDir) {
    let kept = load(&data);

    assert_eq!(kept.about("one"), None);
    assert_eq!(kept.read("one").expect("read"), None);
    assert!(!kept.remove("one"));
    kept.extend("one", NOW).expect("nothing to extend");
    assert_eq!(kept.about("one"), None);
}

#[rstest]
fn a_new_expiry_outlives_the_node(data: TempDir) {
    let kept = two(&data);

    kept.extend("short", NOW + 9).expect("extended");

    assert_eq!(kept.about("short"), Some(until(NOW + 9)));
    let read = load(&data).read("short").expect("read");
    assert_eq!(read, Some((until(NOW + 9), result())));
}

#[rstest]
fn a_removed_result_is_gone_from_the_disk(data: TempDir) {
    let kept = two(&data);

    assert!(kept.remove("short"));

    assert_eq!(kept.about("short"), None);
    let kept = load(&data);
    assert_eq!(kept.about("short"), None);
    assert!(kept.about("long").is_some());
}

#[rstest]
fn a_sweep_deletes_what_expired(data: TempDir) {
    let kept = two(&data);

    kept.sweep(NOW);

    assert_eq!(kept.about("short"), None);
    assert!(kept.about("long").is_some());
    assert!(!data.path().join(DIR).join("short").exists());
    assert!(data.path().join(DIR).join("long").exists());
}

#[rstest]
fn a_damaged_file_is_passed_over_and_a_half_written_one_deleted(data: TempDir) {
    two(&data);
    let dir = data.path().join(DIR);
    fs::write(dir.join("damaged"), "{").expect("damaged");
    fs::write(dir.join("half.tmp"), "{").expect("half written");

    let kept = load(&data);

    assert_eq!(kept.about("damaged"), None);
    assert!(kept.about("long").is_some());
    assert!(dir.join("damaged").exists());
    assert!(!dir.join("half.tmp").exists());
}

#[rstest]
fn a_node_without_a_directory_keeps_results_in_memory() {
    let kept = Kept::default();
    kept.insert("one", until(NOW), result()).expect("kept");
    kept.extend("one", NOW + 1).expect("extended");

    let read = kept.read("one").expect("read");

    assert_eq!(read, Some((until(NOW + 1), result())));
    assert!(kept.remove("one"));
    assert_eq!(kept.read("one").expect("read"), None);
}
