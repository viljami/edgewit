//! The keys and messages of MIT Kerberos's own tests (`t_decrypt.c`) and of RFC 8009, appendix A.

use rstest::rstest;

use super::*;

fn bytes(text: &str) -> Vec<u8> {
    let digits = text.as_bytes().chunks(2);
    digits
        .map(|pair| {
            let pair = str::from_utf8(pair).expect("digits");
            u8::from_str_radix(pair, 16).expect("a byte")
        })
        .collect()
}

#[rstest]
#[case::kind_17_0_bytes(
    17,
    0,
    "5a5c0f0ba54f3828b2195e66ca24a289",
    "",
    "49ff8e11c173d9583a3254fbe7b1f1df36c538e8416784a1672e6676"
)]
#[case::kind_17_1_bytes(
    17,
    1,
    "98450e3f3baa13f5c99beb936981b06f",
    "31",
    "f86742f537b35dc2174a4dbaa920faf9042090b065e1ebb1cad9a65394"
)]
#[case::kind_17_9_bytes(
    17,
    2,
    "9062430c8cda3388922e6d6a509f5b7a",
    "392062797465737373",
    "68fb9679601f45c78857b2bf820fd6e53eca8d42fd4b1d7024a09205abb7cd2ec26c355d2f"
)]
#[case::kind_17_13_bytes(
    17,
    3,
    "033ee6502c54fd23e27791e987983827",
    "31332062797465732062797465",
    "ec366d0327a933bf49330e650e49bc6b974637fe80bf532fe51795b4809718e6194724db948d1fd637"
)]
#[case::kind_17_30_bytes(
    17,
    4,
    "dceeb70b3de76562e689226c76429148",
    "333020627974657320627974657320627974657320627974657320627974",
    "c96081032d5d8eeb7e32b4089f789d0faa481dea74c0f97cbf3146ddfcf8e800156ecb532fc203e30ff600b63b350939fece510f02d7ff1e7bac"
)]
#[case::kind_18_0_bytes(
    18,
    0,
    "17f275f2954f2ed1f90c377ba7f4d6a369aa0136e0bf0c927ad6133c693759a9",
    "",
    "e5094c55ee7b38262e2b044280b069379a95bf95bd8376fb3281b435"
)]
#[case::kind_18_1_bytes(
    18,
    1,
    "b9477e1ff0329c0050e20ce6c72d2dff27e8fe541ab0954429a9cb5b4f7b1e2a",
    "31",
    "406150b97aeb76d43b36b62cc1ecdfbe6f40e95755e0beb5c27825f3a4"
)]
#[case::kind_18_9_bytes(
    18,
    2,
    "b1ae4cd8462aff1677053cc9279aac30b796fb81ce21474dd3ddbcfea4ec76d7",
    "392062797465737373",
    "09957aa25fcaf88f7b39e4406e633012d5fea21853f6478da7065caef41fd454a40824eec5"
)]
#[case::kind_18_13_bytes(
    18,
    3,
    "e5a72be9b7926c1225bafef9c1872e7ba4cdb2b17893d84abd90acdd8764d966",
    "31332062797465732062797465",
    "d8f1aafeec84587cc3e700a774e56651a6d693e174ec4473b5e6d96f80297a653fb818ad893e719f96"
)]
#[case::kind_18_30_bytes(
    18,
    4,
    "f1c795e9248a09338d82c3f8d5b567040b0110736845041347235b1404231398",
    "333020627974657320627974657320627974657320627974657320627974",
    "d1137a4d634cfece924dbc3bf6790648bd5cff7de0e7b99460211d0daef3d79a295c688858f3b34b9cbd6eebae81daf6b734d4d498b6714f1c1d"
)]
#[case::kind_19_0_bytes(
    19,
    2,
    "3705d96080c17728a0e800eab6e0d23c",
    "",
    "ef85fb890bb8472f4dab20394dca781dad877eda39d50c870c0d5a0a8e48c718"
)]
#[case::kind_19_6_bytes(
    19,
    2,
    "3705d96080c17728a0e800eab6e0d23c",
    "000102030405",
    "84d7f30754ed987bab0bf3506beb09cfb55402cef7e6877ce99e247e52d16ed4421dfdf8976c"
)]
#[case::kind_19_16_bytes(
    19,
    2,
    "3705d96080c17728a0e800eab6e0d23c",
    "000102030405060708090a0b0c0d0e0f",
    "3517d640f50ddc8ad3628722b3569d2ae07493fa8263254080ea65c1008e8fc295fb4852e7d83e1e7c48c37eebe6b0d3"
)]
#[case::kind_19_21_bytes(
    19,
    2,
    "3705d96080c17728a0e800eab6e0d23c",
    "000102030405060708090a0b0c0d0e0f1011121314",
    "720f73b18d9859cd6ccb4346115cd336c70f58edc0c4437c5573544c31c813bce1e6d072c186b39a413c2f92ca9b8334a287ffcbfc"
)]
#[case::kind_20_0_bytes(
    20,
    2,
    "6d404d37faf79f9df0d33568d320669800eb4836472ea8a026d16b7182460c52",
    "",
    "41f53fa5bfe7026d91faf9be959195a058707273a96a40f0a01960621ac612748b9bbfbe7eb4ce3c"
)]
#[case::kind_20_6_bytes(
    20,
    2,
    "6d404d37faf79f9df0d33568d320669800eb4836472ea8a026d16b7182460c52",
    "000102030405",
    "4ed7b37c2bcac8f74f23c1cf07e62bc7b75fb3f637b9f559c7f664f69eab7b6092237526ea0d1f61cb20d69d10f2"
)]
#[case::kind_20_16_bytes(
    20,
    2,
    "6d404d37faf79f9df0d33568d320669800eb4836472ea8a026d16b7182460c52",
    "000102030405060708090a0b0c0d0e0f",
    "bc47ffec7998eb91e8115cf8d19dac4bbbe2e163e87dd37f49beca92027764f68cf51f14d798c2273f35df574d1f932e40c4ff255b36a266"
)]
#[case::kind_20_21_bytes(
    20,
    2,
    "6d404d37faf79f9df0d33568d320669800eb4836472ea8a026d16b7182460c52",
    "000102030405060708090a0b0c0d0e0f1011121314",
    "40013e2df58e8751957d2878bcd2d6fe101ccfd556cb1eae79db3c3ee86429f2b2a602ac86fef6ecb647d6295fae077a1feb517508d2c16b4192e01f62"
)]
fn a_message_is_read_with_its_key(
    #[case] kind: i64,
    #[case] usage: u32,
    #[case] key: &str,
    #[case] text: &str,
    #[case] message: &str,
) {
    let key = Key::new(kind, &bytes(key)).expect("a key");
    let mut message = bytes(message);
    assert_eq!(key.decrypt(usage, &message), Some(bytes(text)));
    // For another purpose, changed anywhere, or cut, it is nothing.
    assert_eq!(key.decrypt(usage + 1, &message), None);
    for at in [0, message.len() / 2, message.len() - 1] {
        message[at] ^= 1;
        assert_eq!(key.decrypt(usage, &message), None);
        message[at] ^= 1;
    }
    for length in [0, 11, 12, 24, 27, message.len() - 1] {
        assert_eq!(key.decrypt(usage, &message[..length]), None);
    }
}

#[rstest]
#[case::rc4(23, 16)]
#[case::des(16, 24)]
#[case::too_short(18, 16)]
#[case::too_long(17, 32)]
fn other_keys_are_not_supported(#[case] kind: i64, #[case] length: usize) {
    assert!(Key::new(kind, &vec![1; length]).is_none());
}

#[test]
fn the_carry_of_a_folded_constant_goes_round() {
    // Five numbers of all ones add up to all ones in ones' complement.
    assert_eq!(folded([0xff; 5]), [0xff; BLOCK]);
}

#[test]
fn a_key_is_never_shown() {
    let key = Key::new(18, &[0x5a; 32]).expect("a key");
    assert_eq!(format!("{key:?}"), "Key(Sha1, 256 bits)");
}
