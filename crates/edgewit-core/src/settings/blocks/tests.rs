use rstest::rstest;
use serde_json::{Value, json};

use super::{Level, check};
use crate::{
    catalog::IndexMeta,
    settings::{IndexSettings, Update},
};

fn meta(name: &str, blocks: &Value) -> IndexMeta {
    IndexMeta {
        settings: IndexSettings::parse(&json!({ "blocks": blocks })).unwrap(),
        ..IndexMeta::new(name).unwrap()
    }
}

/// The flood stage block lets deletes and changes of metadata through (ADR 0056), unlike OpenSearch's.
#[rstest]
#[case::flood_stage("read_only_allow_delete", &[Level::Write])]
#[case::write("write", &[Level::Write, Level::Delete])]
#[case::read("read", &[Level::Read])]
#[case::read_only("read_only", &[Level::Write, Level::Delete, Level::MetadataWrite])]
#[case::metadata("metadata", &[Level::MetadataRead, Level::MetadataWrite])]
fn each_block_refuses_its_levels(#[case] block: &str, #[case] refused: &[Level]) {
    let on = meta("logs", &json!({ block: true }));
    let off = meta("logs", &json!({ block: false }));
    for level in [
        Level::Write,
        Level::Delete,
        Level::Read,
        Level::MetadataRead,
        Level::MetadataWrite,
    ] {
        let allowed = on.settings.allow("logs", level).is_ok();
        assert_eq!(allowed, !refused.contains(&level), "{level:?}");
        assert_eq!(off.settings.allow("logs", level), Ok(()), "{level:?}");
    }
}

#[test]
fn the_error_names_every_index_and_block() {
    let indices = [
        meta("a", &json!({"write": true, "read_only": true})),
        meta("b", &json!({})),
        meta("c", &json!({"read_only_allow_delete": true})),
    ];
    let error = check(&indices, Level::Write).unwrap_err();
    assert_eq!(
        error.reason,
        "index [a] blocked by: [FORBIDDEN/5/index read-only (api), FORBIDDEN/8/index write (api)];\
         index [c] blocked by: [TOO_MANY_REQUESTS/12/disk usage exceeded flood-stage watermark, index has \
         read-only-allow-delete block];"
    );
    assert_eq!(check(&indices[1..2], Level::Write), Ok(()));
}

#[rstest]
#[case::lifts_read_only(r#"{"index.blocks.read_only": null}"#, None)]
#[case::sets_metadata(r#"{"index.blocks.metadata": true}"#, None)]
#[case::flood_stage(r#"{"index.blocks.read_only_allow_delete": null}"#, None)]
#[case::write(r#"{"index.blocks.write": null}"#, Some(Level::MetadataWrite))]
#[case::read(r#"{"index.blocks.read": null}"#, Some(Level::MetadataWrite))]
#[case::two(
    r#"{"index.blocks.read_only": null, "index.blocks.metadata": null}"#,
    Some(Level::MetadataWrite)
)]
#[case::another_setting(r#"{"index.priority": 2}"#, Some(Level::MetadataWrite))]
fn one_change_of_a_metadata_block_passes_it(#[case] body: &str, #[case] level: Option<Level>) {
    assert_eq!(Update::from_body(body.as_bytes()).unwrap().level(), level);
}

/// Older nodes know the flood stage block, and lifting a block needs none of them.
#[rstest]
#[case::on(r#"{"index.blocks.write": true}"#, true)]
#[case::off(r#"{"index.blocks.write": false}"#, false)]
#[case::reset(r#"{"index.blocks.write": null}"#, false)]
#[case::flood_stage(r#"{"index.blocks.read_only_allow_delete": true}"#, false)]
#[case::another_setting(r#"{"index.hidden": true}"#, false)]
fn turning_a_new_block_on_needs_new_nodes(#[case] body: &str, #[case] blocks: bool) {
    assert_eq!(Update::from_body(body.as_bytes()).unwrap().blocks(), blocks);
}

/// A stored index without blocks reads as before, and one with blocks keeps what was given.
#[test]
fn blocks_are_stored_when_given() {
    let plain = serde_json::to_value(IndexSettings::default()).unwrap();
    assert_eq!(plain.get("blocks"), None);
    let given = meta("logs", &json!({"write": true, "read": false})).settings;
    let stored = serde_json::to_value(&given).unwrap();
    assert_eq!(stored["blocks"], json!({"write": true, "read": false}));
    assert_eq!(
        serde_json::from_value::<IndexSettings>(stored).unwrap(),
        given
    );
}

#[test]
fn a_block_is_named_as_the_api_names_it() {
    assert!(Update::block("write").is_ok());
    let refused = |name: &str| Update::block(name).unwrap_err().reason;
    assert_eq!(refused("nope"), "No block found with name nope");
    assert!(refused("read_only_allow_delete").contains("for internal use only"));
}

/// The block of an index that is, or is about to be, left only the copies that search.
#[test]
fn a_scaled_index_refuses_writes_and_nothing_else() {
    let mut meta = meta("logs", &json!({}));
    let reason = |meta: &IndexMeta| {
        let refused = meta.settings.allow("logs", Level::Write).unwrap_err();
        assert_eq!(
            meta.settings.allow("logs", Level::Delete),
            Err(refused.clone())
        );
        for level in [Level::Read, Level::MetadataRead, Level::MetadataWrite] {
            assert_eq!(meta.settings.allow("logs", level), Ok(()), "{level:?}");
        }
        refused.reason
    };
    meta.settings.blocks.scale(true);
    assert!(meta.settings.blocks.is_scaling());
    assert_eq!(meta.settings.render_blocks(), None);
    assert_eq!(
        reason(&meta),
        "index [logs] blocked by: [FORBIDDEN/20/index preparing to scale down];"
    );
    meta.settings.blocks.search_only(true);
    assert!(!meta.settings.blocks.is_scaling());
    assert_eq!(
        reason(&meta),
        "index [logs] blocked by: [FORBIDDEN/20/index scaled down];"
    );
    assert_eq!(
        meta.settings.render_blocks(),
        Some(json!({"search_only": "true"}))
    );
    meta.settings.blocks.search_only(false);
    assert_eq!(meta.settings.allow("logs", Level::Write), Ok(()));
    assert_eq!(
        meta.settings.render_blocks(),
        Some(json!({"search_only": "false"}))
    );
}

#[test]
fn a_client_cannot_turn_the_block_of_a_scaled_index_on() {
    let body = json!({"index.blocks.search_only": true});
    let reason = "[index.blocks.search_only] is set by [POST /{index}/_scale]";
    assert_eq!(IndexSettings::parse(&body).unwrap_err().reason, reason);
    let refused = Update::from_body(body.to_string().as_bytes());
    assert_eq!(refused.unwrap_err().reason, reason);
}

#[rstest]
#[case(&json!({"write": true}), true, false)]
#[case(&json!({"read": true}), false, true)]
#[case(&json!({"write": false, "read": false, "read_only": true}), false, false)]
fn the_blocks_of_a_copy_show(#[case] blocks: &Value, #[case] writes: bool, #[case] reads: bool) {
    let blocks = meta("logs", blocks).settings.blocks;
    assert_eq!(
        (blocks.stops_writes(), blocks.stops_reads()),
        (writes, reads)
    );
}
