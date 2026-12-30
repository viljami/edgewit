use std::fs;

use rstest::rstest;

use super::{group_limit, process_limit, share};

#[rstest]
#[case::percent("60%", Some(600))]
#[case::fraction("0.5%", Some(5))]
#[case::spaces(" 100 % ", Some(1000))]
#[case::bytes("2kb", Some(2048))]
#[case::over("101%", None)]
#[case::negative("-1%", None)]
#[case::no_unit("60", None)]
#[case::word("lots", None)]
fn a_share_is_a_percentage_or_a_byte_size(#[case] text: &str, #[case] expected: Option<u64>) {
    assert_eq!(share(text, 1000), expected);
}

#[test]
fn the_lowest_limit_of_the_groups_around_the_process_counts() {
    let root = tempfile::tempdir().expect("a directory");
    let inner = root.path().join("system.slice/edgewit.service");
    fs::create_dir_all(&inner).expect("the groups");
    fs::write(inner.join("memory.max"), "max\n").expect("no limit");
    fs::write(root.path().join("system.slice/memory.max"), "3000\n").expect("a limit");
    let groups = "0::/system.slice/edgewit.service\n";
    assert_eq!(group_limit(root.path(), groups), Some(3000));
    fs::write(inner.join("memory.max"), "2000\n").expect("a lower limit");
    assert_eq!(group_limit(root.path(), groups), Some(2000));
}

#[test]
fn version_one_keeps_memory_in_its_own_tree() {
    let root = tempfile::tempdir().expect("a directory");
    let group = root.path().join("memory/docker");
    fs::create_dir_all(&group).expect("the group");
    fs::write(group.join("memory.limit_in_bytes"), "4096\n").expect("a limit");
    let groups = "5:cpu,cpuacct:/docker\n4:memory:/docker\n";
    assert_eq!(group_limit(root.path(), groups), Some(4096));
}

#[test]
fn without_a_group_there_is_no_limit() {
    let root = tempfile::tempdir().expect("a directory");
    assert_eq!(group_limit(root.path(), "0::/\n"), None);
    assert_eq!(group_limit(root.path(), ""), None);
}

#[rstest]
#[case::none("unlimited", "unlimited", None)]
#[case::data("2147483648", "unlimited", Some(1_073_741_824))]
#[case::the_lower("3000", "2000", Some(1000))]
fn a_process_may_have_a_limit(
    #[case] data: &str,
    #[case] space: &str,
    #[case] expected: Option<u64>,
) {
    let limits = format!(
        "Limit                     Soft Limit           Hard Limit           Units     \n\
         Max data size             {data}           unlimited            bytes     \n\
         Max stack size            1000              unlimited            bytes     \n\
         Max address space         {space}            unlimited            bytes     \n"
    );
    assert_eq!(process_limit(&limits), expected);
    assert_eq!(process_limit(""), None);
}
