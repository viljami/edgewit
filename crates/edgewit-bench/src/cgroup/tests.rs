use super::*;

#[test]
fn v2_adds_anonymous_and_mapped_file_memory() {
    let stat = "anon 1000\nfile 9999\nkernel 5\nfile_mapped 24\nanon_thp 0\n";
    assert_eq!(rss(stat).unwrap(), 1024);
}

#[test]
fn v1_uses_the_hierarchical_totals() {
    let stat = "cache 9999\nrss 1\nmapped_file 2\ntotal_cache 9999\ntotal_rss 2000\ntotal_mapped_file 48\n";
    assert_eq!(rss(stat).unwrap(), 2048);
}

#[test]
fn a_stat_without_the_fields_is_an_error() {
    assert!(rss("cache 1\n").is_err());
}
