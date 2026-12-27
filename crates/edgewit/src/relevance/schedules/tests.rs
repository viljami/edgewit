use super::*;

#[test]
fn schedules_are_kept_in_a_file() {
    let data = tempfile::tempdir().expect("a directory");
    let node = Node {
        data_dir: data.path().to_owned(),
        ..Node::default()
    };
    let schedule = |cron: &str| Schedule {
        cron: cron.to_owned(),
        user: None,
    };
    assert_eq!(load(data.path()).expect("none"), Schedules::new());
    let put = |id: &str, new: Option<&str>| change(&node, id, new.map(schedule)).expect("a file");
    assert_eq!(put("a", Some("0 3 * * *")), None);
    assert_eq!(put("b", Some("0 4 * * *")), None);
    assert_eq!(put("a", Some("0 5 * * *")), Some(schedule("0 3 * * *")));
    assert_eq!(put("b", None), Some(schedule("0 4 * * *")));
    let kept = Schedules::from([("a".to_owned(), schedule("0 5 * * *"))]);
    assert_eq!(load(data.path()).expect("one"), kept);
}

#[test]
fn a_damaged_file_is_an_error() {
    let data = tempfile::tempdir().expect("a directory");
    let path = data.path().join(FILE);
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
    std::fs::write(path, "x").expect("a file");
    let err = load(data.path()).expect_err("no JSON");
    assert!(
        err.to_string().contains("schedules.json is damaged"),
        "{err}"
    );
}
