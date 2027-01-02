use rstest::rstest;

use super::Status;

#[rstest]
fn a_status_is_read_as_it_is_written(
    #[values(Status::Red, Status::Yellow, Status::Green)] status: Status,
) {
    let name = status.as_str();
    assert_eq!(Status::parse(name).map(Status::as_str), Some(name));
    let upper = Status::parse(&name.to_ascii_uppercase());
    assert_eq!(upper.map(Status::as_str), Some(name));
}
