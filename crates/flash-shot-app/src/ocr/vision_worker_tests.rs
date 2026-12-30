use super::{check_support, recognize, worker_result};
use crate::ocr::OcrCancellation;
use std::{ffi::OsString, io, path::Path};

fn arguments(values: &[&str]) -> impl Iterator<Item = OsString> {
    values
        .iter()
        .map(OsString::from)
        .collect::<Vec<_>>()
        .into_iter()
}

#[test]
fn cancelled_requests_never_start_a_worker() {
    let cancellation = OcrCancellation::default();
    cancellation.signal();
    assert_eq!(
        check_support("eng", &cancellation).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    assert_eq!(
        recognize(Path::new("/unused.png"), "eng", &cancellation)
            .unwrap_err()
            .kind(),
        io::ErrorKind::Interrupted
    );
}

#[test]
fn invalid_worker_arguments_do_not_invoke_vision() {
    for args in [
        &[][..],
        &["probe"][..],
        &["probe", "fra"][..],
        &["probe", "eng", "extra"][..],
        &["recognize", "eng"][..],
        &["recognize", "eng", "relative.png"][..],
        &["recognize", "eng", "/unused.png", "extra"][..],
        &["other", "eng"][..],
    ] {
        assert_eq!(
            worker_result(arguments(args)).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }
}
