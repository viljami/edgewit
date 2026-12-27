use edgewit_testkit_kerberos::{CHECKED, INVALID, REALM, SERVICE, Token, keytab};
use rstest::rstest;

use super::*;

/// 2026-01-01 12:00.
const NOW: i64 = 1_767_268_800;
const SENT: &str = "20260101120000Z";

fn acceptor() -> Acceptor {
    Acceptor::new(&[SERVICE.to_owned()], &keytab()).expect("a keytab")
}

fn accepted(token: &Token, now: i64) -> Result<String, Refusal> {
    let name = acceptor().accept(&token.bytes(), now);
    name.map(|name| name.to_string())
}

#[rstest]
#[case::browser("ann", true, "ann@EXAMPLE.TEST")]
#[case::without_spnego("ann", false, "ann@EXAMPLE.TEST")]
#[case::two_parts("ann/admin", true, "ann/admin@EXAMPLE.TEST")]
#[case::escaped(r"a@b\c", true, r"a\@b\\c@EXAMPLE.TEST")]
fn a_token_names_its_user(
    #[case] client: &str,
    #[case] is_negotiated: bool,
    #[case] expected: &str,
) {
    let token = Token {
        is_negotiated,
        ..Token::new(client, SENT)
    };
    assert_eq!(accepted(&token, NOW), Ok(expected.to_owned()));
}

#[test]
fn a_token_is_good_once() {
    let acceptor = acceptor();
    let token = Token::new("ann", SENT).bytes();
    assert!(acceptor.accept(&token, NOW).is_ok());
    assert_eq!(
        acceptor.accept(&token, NOW + 300),
        Err("it was used before")
    );
    // Another one, although of the same second, is not that one.
    let other = Token::new("bob", SENT).bytes();
    assert!(acceptor.accept(&other, NOW + 1).is_ok());
    assert_eq!(acceptor.seen.lock().unwrap().len(), 2);
    // Old ones are too late by themselves, and are forgotten.
    let later = Token::new("ann", "20260101121000Z").bytes();
    assert!(acceptor.accept(&later, NOW + 600).is_ok());
    assert_eq!(acceptor.seen.lock().unwrap().len(), 1);
}

#[rstest]
#[case::on_time(0, true)]
#[case::late(300, true)]
#[case::early(-300, true)]
#[case::too_late(301, false)]
#[case::too_early(-301, false)]
fn clocks_may_differ_by_five_minutes(#[case] by: i64, #[case] is_accepted: bool) {
    let result = accepted(&Token::new("ann", SENT), NOW + by);
    assert_eq!(result.is_ok(), is_accepted, "{result:?}");
}

#[rstest]
#[case::expired("20250101000000Z", "20260101115459Z", Some("its ticket has expired"))]
#[case::just_expired("20250101000000Z", "20260101115500Z", None)]
#[case::not_yet(
    "20260101120501Z",
    "20270101000000Z",
    Some("its ticket is not good yet")
)]
#[case::almost("20260101120500Z", "20270101000000Z", None)]
fn a_ticket_has_its_time(#[case] start: &str, #[case] end: &str, #[case] why: Option<Refusal>) {
    let token = Token {
        start: start.to_owned(),
        end: end.to_owned(),
        ..Token::new("ann", SENT)
    };
    assert_eq!(accepted(&token, NOW).err(), why);
}

#[rstest]
#[case::somebody_else(
    |token: &mut Token| token.sender = "bob".to_owned(),
    "the ticket is that of somebody else"
)]
#[case::another_service(
    |token: &mut Token| token.service = "HTTP/other".to_owned(),
    "no key of the keytab opens its ticket"
)]
#[case::another_key(|token: &mut Token| token.version = 3, "no key of the keytab opens its ticket")]
#[case::to_be_renewed(|token: &mut Token| token.flags = INVALID, "its ticket is not good yet")]
#[case::unchecked_realms(
    |token: &mut Token| token.between = "OTHER.TEST".to_owned(),
    "nobody checked the realms that its ticket came through"
)]
#[case::no_gss(|token: &mut Token| token.checksum = 7, "its authenticator cannot be read")]
#[case::user_to_user(|token: &mut Token| token.is_user_to_user = true, "it is no Kerberos request")]
fn other_tokens_are_refused(#[case] change: fn(&mut Token), #[case] why: &str) {
    let mut token = Token::new("ann", SENT);
    change(&mut token);
    assert_eq!(accepted(&token, NOW), Err(why));
}

#[test]
fn users_of_other_realms_come_through_checked_ones() {
    let token = Token {
        realm: "FAR.TEST".to_owned(),
        between: "OTHER.TEST".to_owned(),
        flags: CHECKED,
        ..Token::new("ann", SENT)
    };
    assert_eq!(accepted(&token, NOW), Ok("ann@FAR.TEST".to_owned()));
}

#[test]
fn a_token_that_was_changed_is_refused() {
    let acceptor = acceptor();
    let token = Token::new("ann", SENT).bytes();
    for at in 0..token.len() {
        let mut changed = token.clone();
        changed[at] ^= 1;
        if let Ok(name) = acceptor.accept(&changed, NOW) {
            // Not all of the frame counts. What is encrypted does.
            assert_eq!(name.to_string(), "ann@EXAMPLE.TEST");
            acceptor.seen.lock().unwrap().clear();
        }
        assert!(acceptor.accept(&token[..at], NOW).is_err());
    }
}

/// The start of an NTLM message, which browsers send without a Kerberos ticket.
#[test]
fn ntlm_is_no_kerberos() {
    let refused = acceptor().accept(b"NTLMSSP\0\x01\0\0\0", NOW);
    assert_eq!(refused, Err("it is no Kerberos request"));
}

#[rstest]
#[case::without_realm(SERVICE, None)]
#[case::whole(&format!("{SERVICE}@{REALM}"), None)]
#[case::any("*", None)]
#[case::other("HTTP/other", Some("has no AES key for [HTTP/other]"))]
#[case::other_realm(
    "HTTP/localhost@OTHER",
    Some("has no AES key for [HTTP/localhost@OTHER]")
)]
fn a_keytab_has_the_key_of_the_service(#[case] name: &str, #[case] why: Option<&str>) {
    let acceptor = Acceptor::new(&[name.to_owned()], &keytab());
    assert_eq!(acceptor.err().as_deref(), why);
}

#[test]
fn only_the_named_services_count() {
    let mut keytab = keytab();
    let other = keytab[2..].to_vec();
    keytab.extend_from_slice(&other);
    let at = keytab.len() - other.len() + 20;
    let service = keytab[at..]
        .iter()
        .position(|byte| *byte == b'l')
        .expect("localhost");
    keytab[at + service] = b'x';
    let acceptor = Acceptor::new(&["HTTP/xocalhost".to_owned()], &keytab).expect("both services");
    let refused = acceptor.accept(&Token::new("ann", SENT).bytes(), NOW);
    assert_eq!(refused, Err("no key of the keytab opens its ticket"));
    assert_eq!(Acceptor::new(&[], b"x").unwrap_err(), "is no keytab");
}
