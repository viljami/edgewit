use rstest::rstest;

use super::*;

// The example of RFC 7677, section 3.
const NONCE: &str = "rOprNGfwEbeRWgbNEkqO";
const ASKED: &str =
    "r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096";
const PROOF: &str = "c=biws,r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,p=dHzbZapWIk4jUhN+Ute9ytag9zjfMHgsqmmiz7AndVQ=";
const SIGNED: &str = "v=6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4=";

fn client() -> Client {
    Client::with(Mechanism::ScramSha256, "user", NONCE.to_owned()).unwrap()
}

#[test]
fn both_sides_show_that_they_know_the_password() {
    let client = client();
    assert_eq!(client.first(), "n,,n=user,r=rOprNGfwEbeRWgbNEkqO");
    let proof = client.prove("pencil", ASKED.as_bytes()).unwrap();
    assert_eq!(proof.message, PROOF);
    assert_eq!(proof.check(SIGNED.as_bytes()), Ok(()));
}

#[rstest]
#[case::another_signature("v=AAAATRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4=")]
#[case::none("e=other-error")]
#[case::no_base64("v=!")]
fn a_broker_that_does_not_know_the_password_is_left(#[case] answer: &str) {
    let proof = client().prove("pencil", ASKED.as_bytes()).unwrap();
    assert_eq!(proof.check(answer.as_bytes()), Err(wrong()));
}

#[rstest]
#[case::another_nonce("r=other,s=W22Z,i=4096")]
#[case::only_the_own_nonce("r=rOprNGfwEbeRWgbNEkqO,s=W22Z,i=4096")]
#[case::no_salt("r=rOprNGfwEbeRWgbNEkqOx,i=4096")]
#[case::too_few_times("r=rOprNGfwEbeRWgbNEkqOx,s=W22Z,i=4095")]
#[case::too_many_times("r=rOprNGfwEbeRWgbNEkqOx,s=W22Z,i=100001")]
#[case::no_number("r=rOprNGfwEbeRWgbNEkqOx,s=W22Z,i=many")]
fn a_wrong_question_gets_no_proof(#[case] asked: &str) {
    let proof = client().prove("pencil", asked.as_bytes());
    assert_eq!(proof.err(), Some(wrong()));
}

#[test]
fn as_many_times_as_allowed_are_hashed() {
    let asked = "r=rOprNGfwEbeRWgbNEkqOx,s=W22Z,i=100000";
    assert!(client().prove("pencil", asked.as_bytes()).is_ok());
}

#[test]
fn a_user_may_have_the_signs_that_divide_a_message() {
    let client = Client::with(Mechanism::ScramSha512, "a=b,c", "x".to_owned()).unwrap();
    assert_eq!(client.first(), "n,,n=a=3Db=2Cc,r=x");
}

#[test]
fn every_sign_in_has_its_own_nonce() {
    let first = || {
        Client::new(Mechanism::ScramSha256, "user")
            .unwrap()
            .unwrap()
            .first()
    };
    assert_ne!(first(), first());
}
