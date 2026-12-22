use edgewit_core::{error::IndexError, search::validate::Checked};

use super::{Shown, show};

#[test]
fn an_error_is_shown_as_validate_shows_it() {
    let checked = vec![
        Checked {
            index: "logs".to_owned(),
            uuid: "test-uuid".to_owned(),
            shard: 1,
            result: Err(IndexError::illegal_argument("bad")),
        },
        Checked {
            index: "logs".to_owned(),
            uuid: "test-uuid".to_owned(),
            shard: 0,
            result: Ok("t:a".to_owned()),
        },
    ];
    assert_eq!(
        show(checked),
        vec![
            Shown {
                index: "logs".to_owned(),
                uuid: "test-uuid".to_owned(),
                shard: 1,
                result: Err("IllegalArgumentException[bad]".to_owned()),
            },
            Shown {
                index: "logs".to_owned(),
                uuid: "test-uuid".to_owned(),
                shard: 0,
                result: Ok("t:a".to_owned()),
            },
        ]
    );
}
