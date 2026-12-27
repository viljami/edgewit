use rstest::rstest;

use super::*;

/// A frame with text headers.
pub fn frame(headers: &[(&str, &str)], payload: &str) -> Vec<u8> {
    let mut written = Vec::new();
    for (name, value) in headers {
        written.push(u8::try_from(name.len()).unwrap());
        written.extend(name.bytes());
        written.push(7);
        written.extend(u16::try_from(value.len()).unwrap().to_be_bytes());
        written.extend(value.bytes());
    }
    raw(&written, payload.as_bytes())
}

fn raw(headers: &[u8], payload: &[u8]) -> Vec<u8> {
    let all = u32::try_from(16 + headers.len() + payload.len()).unwrap();
    let mut frame = all.to_be_bytes().to_vec();
    frame.extend(u32::try_from(headers.len()).unwrap().to_be_bytes());
    frame.extend([9; 4]);
    frame.extend(headers);
    frame.extend(payload);
    frame.extend([9; 4]);
    frame
}

#[test]
fn frames_come_in_any_pieces() {
    let long = "x".repeat(300);
    let mut all = frame(&[(":event-type", "messageStart")], &long);
    all.extend(frame(&[(":exception-type", "throttlingException")], "{}"));
    all.extend(frame(&[(":error-code", "e"), ("other", "o")], ""));
    let wanted = [
        Frame {
            event: "messageStart".to_owned(),
            payload: long.into_bytes(),
            exception: None,
        },
        Frame {
            exception: Some("throttlingException".to_owned()),
            payload: b"{}".to_vec(),
            ..Frame::default()
        },
        Frame {
            exception: Some("e".to_owned()),
            ..Frame::default()
        },
    ];
    for size in [1, 7, all.len()] {
        let mut frames = Frames::default();
        let read = all.chunks(size).map(|piece| frames.read(piece).unwrap());
        assert_eq!(read.flatten().collect::<Vec<_>>(), wanted, "{size}");
    }
}

#[test]
fn headers_of_other_types_are_passed_over() {
    let mut headers = Vec::new();
    for (kind, size) in [
        (0, 0),
        (1, 0),
        (2, 1),
        (3, 2),
        (4, 4),
        (5, 8),
        (8, 8),
        (9, 16),
    ] {
        headers.extend([1, b'a', kind]);
        headers.extend(vec![7; size]);
    }
    headers.extend([1, b'a', 6, 0, 2, 7, 7]);
    headers.extend([11]);
    headers.extend(b":event-type");
    headers.extend([7, 0, 1, b'e']);
    let read = Frames::default().read(&raw(&headers, b"")).unwrap();
    assert_eq!(read[0].event, "e");
}

#[rstest]
#[case::another_type(raw(&[1, b'a', 10], b""))]
#[case::name_too_long(raw(&[5, b'a'], b""))]
#[case::value_too_long(raw(&[1, b'a', 7, 0, 5, b'x'], b""))]
#[case::shorter_than_its_headers([&15_u32.to_be_bytes()[..], &[0; 8]].concat())]
#[case::too_long([&(25 * 1024 * 1024 + 1_u32).to_be_bytes()[..], &[0; 8]].concat())]
fn what_is_no_frame_is_refused(#[case] bytes: Vec<u8>) {
    assert_eq!(Frames::default().read(&bytes).unwrap_err().status, 502);
}

#[test]
fn a_frame_may_be_as_long_as_aws_says() {
    let head = [&(25 * 1024 * 1024_u32).to_be_bytes()[..], &[0; 8]].concat();
    assert_eq!(Frames::default().read(&head), Ok(vec![]));
}
