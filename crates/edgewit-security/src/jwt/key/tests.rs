use ring::{
    rand::SystemRandom,
    signature::{
        ECDSA_P256_SHA256_FIXED_SIGNING, ECDSA_P384_SHA384_FIXED_SIGNING, EcdsaKeyPair,
        EcdsaSigningAlgorithm, KeyPair as _,
    },
};
use rstest::rstest;
use serde_json::json;

use super::*;

/// The public half of a key made for these tests with OpenSSL, and its signatures of [`SIGNED`].
const RSA_KEY: &str = "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA55h42OtmsfH2EmDU1Ys6
L1BSSDgoEhdox8kJAH4kYlsFNemMMWESk9nkQo55gm2Ry6Ker+BJVHgwu/TG3y5O
mt22oR4YZc54yHLREggGAHd5p4+OVtQe9KHPWRibIY4FVB7+rbFzorC3RvUhFLGU
NSuMDxhSOKcqBTqwb4Hs9zsBkiq7zYKAuLd6YG2+JdsEXfmdM7r5idPwhrpv2gUd
GJLPKhFD0OZxdOwkeYFYgTYXdcWFmrD32vFidc4nz+bplaybBp2PrVY82t2jKPS0
SUqlCMxko0X9zSRW1Lgd99icHTui7F6zUNE/6m8fRW0kMTQUUvqNNBf5myVEVmZH
lwIDAQAB";
const MODULUS: &str = "55h42OtmsfH2EmDU1Ys6L1BSSDgoEhdox8kJAH4kYlsFNemMMWESk9nkQo55gm2Ry6Ker-BJVHgwu_TG3y5Omt22oR4YZc54yHLREggGAHd5p4-OVtQe9KHPWRibIY4FVB7-rbFzorC3RvUhFLGUNSuMDxhSOKcqBTqwb4Hs9zsBkiq7zYKAuLd6YG2-JdsEXfmdM7r5idPwhrpv2gUdGJLPKhFD0OZxdOwkeYFYgTYXdcWFmrD32vFidc4nz-bplaybBp2PrVY82t2jKPS0SUqlCMxko0X9zSRW1Lgd99icHTui7F6zUNE_6m8fRW0kMTQUUvqNNBf5myVEVmZHlw";
const CLAIMS: &str = "eyJzdWIiOiJhbm4iLCJyb2xlcyI6WyJhZG1pbiJdfQ";
const RS256: (&str, &str) = (
    "eyJhbGciOiJSUzI1NiJ9",
    "EXaRsOJ1lnXFCLHcY3Q46swOHu4JsoERLWSYE9QKBDEwq3vtKmqGAWozn4pVBSj5cH_PupumiLq9X-khzQejyTuoWout7BZtjSJcO47SBxvAtNsR_rE-vOrERVZBNXI6HA8J0YzKZoX9y5A-wb1cyEuoCYUJT_11T5PPGPtFbwAqM-UnHR2nYOpOE_ew_h0Ms0-IfA3t0cOPC03C4-H51OsqcPTumNIOcjIn-K5hozsSs3EpNHZmK-Cjl9m6RSGIAVZSfbkxYHkvRMOQsWJ0tf8W_b_9PMx_CERprEprHN8yNEuLcn57KPgexrKRz1hmuxYQv1AIFSwRHWXycCJXvg",
);
const PS256: (&str, &str) = (
    "eyJhbGciOiJQUzI1NiJ9",
    "rdnQLixRL8icPSlMZdvJ09eMiWADsXW3xlFuYdyfqgW7qGWkXCbwPRjwybbNl95BX9cG1qrPJlqtiKJjtxR_gd9ltkofKSlPHUpdYvtrtSB3UuUgmqg4hRLchRCRmsMbGROgJjsrelm3AOo-Pnlr6QNjx63SHGkzQSRQFSe7MmyLe5vOtz8X5O86roCV9EH7KJw4VSosjjKz6AvYCaxhqgEnkXzzPWmaBTkj91ccg_NcWoChqtMxsjo9ktjez8xs8El68PAT_59ALV-apTKOJnzkrYLJ7loUj_-7w9W05Il6g0cLx_h_sH03FrMjrIPPUI9MAQ3iCNTNY8GMhkKtnQ",
);

const MESSAGE: &[u8] = b"signed";

/// The key's signatures of [`MESSAGE`].
const LONGER_HASHES: [(&str, &str); 4] = [
    (
        "RS384",
        "HAckZrPxytZE7314PIS8NNYusbwAgDmF_2h45KCm4G3cdw0t0qB0Owbd7Ke7eUBbdoXfAro11_b4YaDHjy3XcJwLCCdnZTZmg51VrsQjHtAOHWxzpjHKXTj_NmD7fotvQz0rDQ4Q2u8lXVtB_Cd20ItA5-_rDV7-N5X04KCHLOVzTqFyfuzjbYnjzBNqH6wZvYmzFDJ_96gd1JUs8ZNNfGvq3aBetueEFGtvi_pHxqqBj0F0X6ZJiFJHGFRtX2MKcr8oxgUzXb4BTKFkZA-PufdrNktaTvPjkjh1FjXURFjomAlfm0B74Ac1O-zqpIdBrZt4TF4JjP1avyQzJqBatQ",
    ),
    (
        "RS512",
        "Qbsyhs-jHOJ6vvgAHlDXtDPbNLwO9cYhZKi7toMEH0Aheyg4RxgrBWwGpYvSUFbNJYa1v5dZ6C45TK-j98MAk4a0yCoSFLPj7rYjVQ6Gd0PzLZOuV9ao37YU9p9uhJPNyMtko3s-K3D0r46Np037TyZlKtfoTuNm7YLEx6_BYn5IuvkXS2YzmYJ9XOS8EqnHCE9O8cAPdaS2b3JNVPi6sIrVlw-yu9ane42LODsfjCF9ihzXiOtw18k_-Q9i0b3jfgAX1_ItqXsL0XtqHaATHIfx98PgqyI72vAaDgDzBQr859ymme4Dt6HFNFFvwtsjxaJ4D4wFawq40L8If0XoIw",
    ),
    (
        "PS384",
        "e9vZRB1-o1xtPLYA8GIXHZY_N28VyiIQba5clmsPR9bDd3h14EEht_UANQiDpB9CJY0hfmvachYDFZNzLygJjcuh13AVCd2i2zqFrCTeOL3PyWme2z0W_tJ3Kd3q0KUNU62kmYGmLZrXG-92vRpoIzzkAQMTruDUqV5QHwtL1fNKxhfGXSJB1hoDs36_W-RJrztgXu-REe_Xt6CSE3LQ4zCL4dNdgwHfoJZRcYujIDKaqFG0i1qutZgziYw2op1qd_UWMrXUyokJpGM0XEnw3c510uVMuhS1zpEfLiyLtFbZVGZPxseMr0Aij5MF6sdOTnD3sAJeYueauphUcO-1Vw",
    ),
    (
        "PS512",
        "52OfD4cdOy-IVbOB_Lp_-qJuIBejVq0EeglWrs7AF-rZQMCfCvO-LaQkFdoQTHE0l7cQcx92JywPu7I_jx303O5KNTaNoPMYK5F9Js2xe8LvohySJuS7O7xalA2-Q190HHQh4KYMOCC2px872sAyuUp4FSmrAlEgTUAL62sfP9Xpc7OFXHOHqLDnAQLs8ybgZOD0WSQK9JuLJc0IVcknDOwr1AJ9bqlRZmLr1PH95skX7LugFUbavZS-lYNzmIOfbTH_LZ1mzaJ_RPkFrnbr2GGFwRtDyGz5FIPQZZ6FMZ7lJgJUBt2alxuRfrxvtsl0noLRWh0ojc3yB0PM9fGwzA",
    ),
];

fn pem(body: &str) -> String {
    format!("-----BEGIN PUBLIC KEY-----\n{body}\n-----END PUBLIC KEY-----\n")
}

fn decoded(text: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD.decode(text).expect("base64")
}

fn rsa_jwk() -> Value {
    json!({"kty": "RSA", "n": MODULUS, "e": "AQAB", "kid": "one", "use": "sig"})
}

#[rstest]
#[case::pem(Key::from_setting(&pem(RSA_KEY)).expect("a key"))]
#[case::without_its_lines(Key::from_setting(RSA_KEY).expect("a key"))]
#[case::jwk(Key::from_jwk(&rsa_jwk()).expect("a key"))]
#[case::jwk_with_a_zero_in_front(
    Key::from_jwk(&json!({"kty": "RSA", "n": URL_SAFE_NO_PAD.encode([&[0][..], &decoded(MODULUS)].concat()), "e": "AQAB"}))
        .expect("a key")
)]
fn an_rsa_key_checks_both_kinds_of_rsa_signatures(#[case] key: Key) {
    for (algorithm, (header, signature)) in [("RS256", RS256), ("PS256", PS256)] {
        let message = format!("{header}.{CLAIMS}");
        let signature = decoded(signature);
        assert!(key.verifies(algorithm, message.as_bytes(), &signature));
        assert!(!key.verifies(algorithm, b"other", &signature));
        for other in ["RS384", "RS512", "PS384", "PS512", "HS256", "ES256", "none"] {
            assert!(
                !key.verifies(other, message.as_bytes(), &signature),
                "{other}"
            );
        }
    }
}

/// The key pair's public point as a `SubjectPublicKeyInfo` with the curve `curve`.
fn spki(curve: &[u8], point: &[u8]) -> String {
    let tagged = |tag: u8, value: &[u8]| {
        let length = u8::try_from(value.len()).expect("short");
        let length = if length < 0x80 {
            vec![length]
        } else {
            vec![0x81, length]
        };
        [&[tag][..], &length, value].concat()
    };
    let ec: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
    let algorithm = [tagged(OBJECT_ID, ec), tagged(OBJECT_ID, curve)].concat();
    let key = [&[0][..], point].concat();
    let info = [tagged(SEQUENCE, &algorithm), tagged(BIT_STRING, &key)].concat();
    STANDARD.encode(tagged(SEQUENCE, &info))
}

#[rstest]
#[case::p256("ES256", "P-256", P256, &ECDSA_P256_SHA256_FIXED_SIGNING, "ES384")]
#[case::p384("ES384", "P-384", P384, &ECDSA_P384_SHA384_FIXED_SIGNING, "ES256")]
fn a_curve_key_checks_the_signatures_of_its_curve(
    #[case] algorithm: &str,
    #[case] curve: &str,
    #[case] id: &[u8],
    #[case] signing: &'static EcdsaSigningAlgorithm,
    #[case] other: &str,
) {
    let random = SystemRandom::new();
    let pair = EcdsaKeyPair::generate_pkcs8(signing, &random).expect("a pair");
    let pair = EcdsaKeyPair::from_pkcs8(signing, pair.as_ref(), &random).expect("a pair");
    let signature = pair.sign(&random, MESSAGE).expect("a signature");
    let point = pair.public_key().as_ref();
    let (x, y) = point[1..].split_at(point.len() / 2);
    let jwk = json!({"kty": "EC", "crv": curve, "x": URL_SAFE_NO_PAD.encode(x), "y": URL_SAFE_NO_PAD.encode(y)});

    for key in [
        Key::from_jwk(&jwk).expect("a key"),
        Key::from_setting(&pem(&spki(id, point))).expect("a key"),
    ] {
        assert!(key.verifies(algorithm, MESSAGE, signature.as_ref()));
        assert!(!key.verifies(algorithm, b"other", signature.as_ref()));
        assert!(!key.verifies(other, MESSAGE, signature.as_ref()));
    }
}

/// As OpenSearch 3.10.1: a secret signs only with hashes that are no longer than it.
#[rstest]
#[case(32, &["HS256"])]
#[case(47, &["HS256"])]
#[case(48, &["HS256", "HS384"])]
#[case(64, &["HS256", "HS384", "HS512"])]
fn a_secret_is_at_least_as_long_as_the_hash(#[case] length: usize, #[case] expected: &[&str]) {
    let secret = vec![b'k'; length];
    let key = Key::from_setting(&STANDARD.encode(&secret)).expect("a key");
    let kinds = [
        ("HS256", hmac::HMAC_SHA256),
        ("HS384", hmac::HMAC_SHA384),
        ("HS512", hmac::HMAC_SHA512),
    ];
    let verified: Vec<_> = kinds
        .into_iter()
        .filter(|(name, kind)| {
            let tag = hmac::sign(&hmac::Key::new(*kind, &secret), MESSAGE);
            key.verifies(name, MESSAGE, tag.as_ref())
        })
        .map(|(name, _)| name)
        .collect();
    assert_eq!(verified, expected);
    assert!(!key.verifies("HS256", MESSAGE, b"wrong"));
    assert!(!key.verifies("RS256", MESSAGE, b""));
}

/// A public key that anyone knows must not pass as the secret of a forged token.
#[test]
fn a_public_key_is_never_a_secret() {
    let text = pem(RSA_KEY);
    let key = Key::from_setting(&text).expect("a key");
    let der = STANDARD.decode(RSA_KEY.replace('\n', "")).expect("base64");
    for secret in [text.as_bytes(), &der] {
        let forged = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, secret), MESSAGE);
        assert!(!key.verifies("HS256", MESSAGE, forged.as_ref()));
    }
}

#[rstest]
#[case::text("not a key!", "neither a PEM public key nor base64")]
#[case::short("a2V5", "less than 32 bytes")]
#[case::p521(
    &pem("MIGbMBAGByqGSM49AgEGBSuBBAAjA4GGAAQBoCjLy8fUVdo3fg11CnjXdXCsyqVe
Q8VdGA6VIli8qGR+ZAguDkf2EQD9qgBzqgb3hkL1uE+FX0CYnygLKZqrYFsBPATU
jECFQmmfvXZJx9tPCBKnGKK0TB/bc4kiP72DF2Fh4u3oguv0NBahxtiG+fk7yVRm
nipdSJhrUgIT4EfZ1Ec="),
    "of RSA, P-256 or P-384"
)]
// Without the lines of PEM, a key that cannot be used looks like a secret, and everyone may know it.
#[case::ed25519_without_pem(
    "MCowBQYDK2VwAyEAt5g1eJz/uNUMkZzB1xya227IxEdYijLUI+vXDLR6+vo=",
    "a public one is no secret"
)]
#[case::pem_of_anything(&pem("c2VjcmV0IHNlY3JldCBzZWNyZXQgc2VjcmV0IHNlY3JldA=="), "of RSA, P-256 or P-384")]
#[case::pem_in_base64(&STANDARD.encode(pem(RSA_KEY)), "a public one is no secret")]
fn a_setting_that_is_no_key_is_refused(#[case] text: &str, #[case] why: &str) {
    let refusal = Key::from_setting(text).expect_err("no key");
    assert!(refusal.contains(why), "{refusal}");
    assert!(!refusal.contains(text), "{refusal}");
}

/// A secret may start as a key in DER does.
#[test]
fn a_secret_that_only_starts_like_a_key_is_a_secret() {
    let secret = [&[SEQUENCE, 5][..], &[7; 40]].concat();
    let key = Key::from_setting(&STANDARD.encode(&secret)).expect("a secret");
    let signature = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &secret), MESSAGE);
    assert!(key.verifies("HS256", MESSAGE, signature.as_ref()));
}

#[rstest]
#[case::for_encryption("use", json!("enc"))]
#[case::another_type("kty", json!("oct"))]
#[case::no_modulus("n", Value::Null)]
fn a_web_key_that_cannot_check_signatures_is_passed_over(#[case] name: &str, #[case] value: Value) {
    let mut jwk = rsa_jwk();
    jwk[name] = value;
    assert_eq!(Key::from_jwk(&jwk), None);
}

#[test]
fn a_web_key_checks_only_the_algorithm_it_names() {
    let message = format!("{}.{CLAIMS}", RS256.0);
    let mut jwk = rsa_jwk();
    for (algorithm, expected) in [("RS256", true), ("RS512", false)] {
        jwk["alg"] = json!(algorithm);
        let key = Key::from_jwk(&jwk).expect("a key");
        let verified = key.verifies("RS256", message.as_bytes(), &decoded(RS256.1));
        assert_eq!(verified, expected, "{algorithm}");
        assert_eq!(key.id.as_deref(), Some("one"));
    }
}

#[test]
fn a_point_of_the_wrong_size_is_no_key() {
    let coordinate = URL_SAFE_NO_PAD.encode([1; 31]);
    let whole = URL_SAFE_NO_PAD.encode([1; 32]);
    for (x, y) in [(&coordinate, &whole), (&whole, &coordinate)] {
        let jwk = json!({"kty": "EC", "crv": "P-256", "x": x, "y": y});
        assert_eq!(Key::from_jwk(&jwk), None);
    }
}

#[test]
fn a_key_shows_no_secret_in_logs() {
    let secret = STANDARD.encode([b'k'; 32]);
    let shown = format!("{:?}", Key::from_setting(&secret).expect("a key"));
    assert_eq!(shown, "Key(secret, None)");
}

/// Each algorithm of an RSA key has a hash and a padding of its own.
#[test]
fn an_rsa_key_checks_every_rsa_algorithm() {
    let key = Key::from_setting(RSA_KEY).expect("a key");
    for (algorithm, signature) in LONGER_HASHES {
        assert!(
            key.verifies(algorithm, MESSAGE, &decoded(signature)),
            "{algorithm}"
        );
        assert!(!key.verifies("RS256", MESSAGE, &decoded(signature)));
    }
}
