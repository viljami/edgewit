use super::*;

#[test]
fn a_value_wins_over_a_file() {
    let value = Secret("changeme".to_owned());
    let password = Password::of(Some(&value), Some(Path::new("/nowhere")), "key");
    assert_eq!(password.expect("one").read().as_deref(), Ok("changeme"));
    assert!(Password::of(None, None, "key").is_none());
}

#[test]
fn a_file_is_read_each_time_without_its_line_end() {
    let dir = tempfile::tempdir().expect("a directory");
    let file = dir.path().join("password");
    let password = Password::of(None, Some(&file), "key").expect("one");
    let refusal = password.read().expect_err("there is no file");
    assert!(
        refusal.starts_with("cannot read password_file: "),
        "{refusal}"
    );
    for (text, read) in [("changeme\r\n", "changeme"), (" test \n", " test ")] {
        std::fs::write(&file, text).expect("written");
        assert_eq!(password.read().as_deref(), Ok(read));
    }
}
