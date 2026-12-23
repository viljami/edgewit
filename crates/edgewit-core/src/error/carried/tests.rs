use std::io;

use tantivy::TantivyError;

use crate::error::{ErrorKind, IndexError};

#[test]
fn an_error_comes_back_from_tantivy_as_it_was() {
    let error = IndexError::illegal_argument("no");
    let through = io::Error::other(TantivyError::from(error.clone()));
    assert_eq!(IndexError::from(through), error);
}

#[test]
fn tantivys_own_errors_are_io_errors() {
    let own = TantivyError::InvalidArgument("x".to_owned());
    let error = IndexError::from(io::Error::other(own));
    assert_eq!(error.kind, ErrorKind::IoException);
}
