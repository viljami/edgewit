use super::*;

fn row(docs: u64, rss_mib: u64, disk_mib: u64, arch: &str) -> Row {
    Row {
        docs,
        rss_bytes: rss_mib << 20,
        disk_bytes: disk_mib << 20,
        arch: arch.to_owned(),
    }
}

#[test]
fn csv_round_trips() {
    let rows = vec![row(100_000, 40, 12, "amd64"), row(100_000, 38, 12, "arm64")];
    let csv = to_csv(&rows);
    assert!(csv.starts_with("docs,rss_bytes,disk_bytes,arch\n100000,41943040,12582912,amd64\n"));
    assert_eq!(parse(&csv).unwrap(), rows);
    assert_eq!(parse("").unwrap(), []);
}

#[test]
fn a_csv_with_another_header_or_short_rows_is_refused() {
    assert!(parse("a,b\n1,2\n").is_err());
    assert!(parse("docs,rss_bytes,disk_bytes,arch\n1,2,3\n").is_err());
}

#[test]
fn each_architecture_gets_a_chart_and_a_table() {
    let rows = [
        row(200_000, 80, 30, "arm64"),
        row(100_000, 40, 12, "amd64"),
        row(200_000, 75, 24, "amd64"),
    ];
    let markdown = render(&rows);
    assert_eq!(
        markdown
            .split("### ")
            .skip(1)
            .map(|part| &part[..5])
            .collect::<Vec<_>>(),
        ["amd64", "arm64"]
    );
    assert!(markdown.contains(
        "    x-axis \"documents (thousands)\" [100, 200]\n    y-axis \"RSS (MiB)\" 0 --> 100\n    line [40, 75]\n"
    ));
    assert!(markdown.contains("| 200000 | 75 | 24 |\n"));
}
