use super::*;

#[test]
fn a_truncated_page_gives_its_objects_prefixes_and_next_token() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Name>bucket</Name><Prefix>base/</Prefix><KeyCount>2</KeyCount><IsTruncated>true</IsTruncated>
  <NextContinuationToken>1ueGcxLPRx1Tr/XYExHnhbYLgveDs2J/wm36Hy4vbOwM=</NextContinuationToken>
  <Contents><Key>base/_blobs/a.json</Key><LastModified>2026-12-20T10:00:00.000Z</LastModified><Size>12</Size></Contents>
  <Contents><Key>base/s1/snapshot.json</Key><LastModified>2026-12-20T11:00:00.000Z</LastModified><Size>3</Size></Contents>
  <CommonPrefixes><Prefix>base/s&amp;1/</Prefix></CommonPrefixes>
</ListBucketResult>"#;
    assert_eq!(
        parse(xml),
        Page {
            objects: vec![
                (
                    "base/_blobs/a.json".to_owned(),
                    12,
                    "2026-12-20T10:00:00.000Z".to_owned()
                ),
                (
                    "base/s1/snapshot.json".to_owned(),
                    3,
                    "2026-12-20T11:00:00.000Z".to_owned()
                ),
            ],
            prefixes: vec!["base/s&1/".to_owned()],
            next: Some("1ueGcxLPRx1Tr/XYExHnhbYLgveDs2J/wm36Hy4vbOwM=".to_owned()),
        }
    );
}

#[test]
fn the_last_page_has_no_next_token() {
    let xml = "<ListBucketResult><IsTruncated>false</IsTruncated></ListBucketResult>";
    assert_eq!(parse(xml), Page::default());
}
