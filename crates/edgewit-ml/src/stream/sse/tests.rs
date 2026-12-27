use super::*;

#[test]
fn an_event_ends_with_an_empty_line() {
    let mut lines = Lines::default();
    assert!(lines.read(b": hello\nevent: x\ndata: a").is_empty());
    assert!(lines.read(b"b\r\n").is_empty());
    assert_eq!(lines.read(b"\r\ndata:c\n\n\n"), ["ab", "c"]);
}

#[test]
fn an_event_can_have_many_lines_of_data() {
    let mut lines = Lines::default();
    let all = "data: ä\ndata:  b\n\n".as_bytes();
    let (first, second) = all.split_at(7);
    let mut events = lines.read(first);
    events.extend(lines.read(second));
    assert_eq!(events, ["ä\n b"]);
}
