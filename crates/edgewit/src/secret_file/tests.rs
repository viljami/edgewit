use std::{fs, os::unix::fs::PermissionsExt};

use rstest::rstest;

use super::exposure_warning;

#[rstest]
#[case::owner_only(0o600, false)]
#[case::owner_read_only(0o400, false)]
#[case::group_readable(0o640, false)]
#[case::world_readable(0o644, true)]
#[case::group_writable(0o620, true)]
#[case::world_writable(0o602, true)]
fn only_a_file_others_can_read_or_change_draws_a_warning(#[case] mode: u32, #[case] warns: bool) {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("token");
    fs::write(&path, "not-a-real-token").expect("write");
    fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod");
    let warning = exposure_warning(&path, "auth.token_file");
    assert_eq!(warning.is_some(), warns, "{mode:o}: {warning:?}");
    if let Some(warning) = warning {
        assert_eq!(
            warning,
            format!(
                "auth.token_file {} has mode {mode:o}: other users can read or change it; make it readable by its \
                 owner only (chmod 600), or set `mode: 0400` on a Docker or Kubernetes secret",
                path.display()
            )
        );
    }
}

#[test]
fn a_missing_file_draws_no_warning() {
    assert_eq!(
        exposure_warning(
            std::path::Path::new("/nonexistent/token"),
            "auth.token_file"
        ),
        None
    );
}
