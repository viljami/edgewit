use rstest::rstest;

use super::*;

const NOW: i64 = 1_798_048_667_372;

fn comment(author: Option<&str>) -> Comment {
    let author = author.map(|name| Author {
        name: name.to_owned(),
    });
    Comment::new("a1".to_owned(), "looked at it".to_owned(), author, NOW)
}

#[test]
fn a_comment_shows_the_name_of_its_author() {
    let mut comment = comment(Some("ann"));
    let expected = json!({
        "entity_id": "a1", "entity_type": "alert", "content": "looked at it", "created_time": NOW,
        "last_updated_time": null, "user": "ann",
    });
    assert_eq!(comment.render(), expected);
    comment.change("fixed".to_owned(), NOW + 1000);
    let expected = json!({
        "content": "fixed", "created_time": "2026-12-23T17:57:47.372Z",
        "last_updated_time": "2026-12-23T17:57:48.372Z", "user": "ann",
    });
    assert_eq!(comment.model(), expected);
    let kept = serde_json::to_value(&comment).unwrap();
    assert_eq!(kept["user"], json!({"name": "ann"}));
    assert_eq!(serde_json::from_value::<Comment>(kept).unwrap(), comment);
}

#[rstest]
#[case::its_author(Some("ann"), "ann", "reader", true)]
#[case::somebody_else(Some("ann"), "bob", "reader", false)]
#[case::an_admin(Some("ann"), "bob", "all_access", true)]
#[case::nobody_signed_it(None, "bob", "reader", true)]
fn a_comment_belongs_to_its_author(
    #[case] author: Option<&str>,
    #[case] name: &str,
    #[case] role: &str,
    #[case] expected: bool,
) {
    let roles = [role.to_owned()];
    assert_eq!(comment(author).is_open_to(name, roles.iter()), expected);
}

/// Java counts an emoji as two characters.
#[rstest]
#[case::text(json!({"content": "12345"}), Ok("12345"))]
#[case::spaces(json!({"content": "  "}), Ok("  "))]
#[case::too_long(json!({"content": "123456"}), Err("Comment content exceeds max length of 5 characters"))]
#[case::emojis(json!({"content": "🔥🔥🔥"}), Err("Comment content exceeds max length of 5 characters"))]
#[case::empty(json!({"content": ""}), Err("Missing comment content"))]
#[case::missing(json!({}), Err("Missing comment content"))]
#[case::null(json!({"content": null}), Err("Missing comment content"))]
#[case::a_list(json!([]), Err("Missing comment content"))]
#[case::a_number(json!({"content": 5}), Err("[content] must be a text, not 5"))]
fn a_comment_says_something_short(#[case] body: Value, #[case] expected: Result<&str, &str>) {
    let read = content(&body, 5).map_err(|refusal| refusal.reason);
    assert_eq!(read.as_deref().map_err(String::as_str), expected);
}

#[test]
fn comments_are_kept_in_hidden_indices_and_found_by_their_alert() {
    let index = index();
    assert_eq!(index["settings"]["index"]["hidden"], true);
    let fields = &index["mappings"]["properties"];
    assert_eq!(fields["entity_id"]["type"], "keyword");
    assert_eq!(fields["created_time"]["type"], "date");
}
