use bytes::{BufMut, BytesMut};

use super::*;

#[test]
fn leaves_a_batch_that_is_cut_off() {
    let mut cut = BytesMut::new();
    cut.put_i64(7);
    cut.put_i32(100);
    cut.put_slice(&[0; 99]);

    assert_eq!(read(cut.freeze(), 7, Vec::new()), Ok((Vec::new(), 7)));
}

#[test]
fn refuses_what_is_no_batch() {
    let mut wrong = BytesMut::new();
    wrong.put_i64(7);
    wrong.put_i32(-1);
    assert!(matches!(
        read(wrong.freeze(), 7, Vec::new()),
        Err(Error::Failed(_))
    ));

    let mut damaged = BytesMut::new();
    damaged.put_i64(7);
    damaged.put_i32(60);
    damaged.put_slice(&[2; 60]);
    assert!(matches!(
        read(damaged.freeze(), 7, Vec::new()),
        Err(Error::Failed(_))
    ));
}
