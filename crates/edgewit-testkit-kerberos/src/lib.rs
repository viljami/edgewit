//! Kerberos as a test needs it: the keytab of a service, and the tokens of users that a Kerberos server would have signed in.
//! The keys are made up, and everything is encrypted with `aes256-cts-hmac-sha384-192` (RFC 8009), whose keys are the
//! simplest to derive.

#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicU16, Ordering};

use aes::{
    Aes256, Block,
    cipher::{BlockCipherEncrypt, KeyInit},
};
use ring::hmac;

pub const REALM: &str = "EXAMPLE.TEST";
/// The service, without its realm.
pub const SERVICE: &str = "HTTP/localhost";
/// The version of the key of the service.
pub const VERSION: u8 = 2;

static NUMBER: AtomicU16 = AtomicU16::new(0);

/// The number of the encryption type.
const KIND: u8 = 20;
const SERVICE_KEY: [u8; 32] = [7; 32];
const SESSION_KEY: [u8; 32] = [9; 32];

/// The bit of the flag of a ticket that is not good yet.
pub const INVALID: u32 = 1 << (31 - 7);
/// The bit of the flag that the realms in between were checked.
pub const CHECKED: u32 = 1 << (31 - 12);

/// A keytab with the key of [`SERVICE`].
#[must_use]
pub fn keytab() -> Vec<u8> {
    let counted = |text: &[u8]| [&length(text.len())[..], text].concat();
    let parts: Vec<u8> = SERVICE
        .split('/')
        .flat_map(|part| counted(part.as_bytes()))
        .collect();
    let entry = [
        &[0, 2][..],
        &counted(REALM.as_bytes()),
        &parts,
        &[0, 0, 0, 1, 0, 0, 0, 0, VERSION, 0, KIND],
        &counted(&SERVICE_KEY),
    ]
    .concat();
    [&[5, 2, 0, 0][..], &length(entry.len()), &entry].concat()
}

/// The token of a user, with what a test may want to be wrong in it.
#[derive(Debug, Clone)]
pub struct Token {
    /// The user in the ticket, without its realm.
    pub client: String,
    pub realm: String,
    /// The user who says that the ticket is its own.
    pub sender: String,
    pub service: String,
    pub version: u8,
    pub flags: u32,
    /// The realms between that of the user and that of the service.
    pub between: String,
    /// When the ticket starts and ends, and when it is sent, as `20260101120000Z`.
    pub start: String,
    pub end: String,
    pub sent: String,
    /// What makes this token another one than the last one of the same second.
    pub number: u16,
    /// The kind of the checksum in the authenticator.
    pub checksum: u16,
    /// Whether the ticket is encrypted with the key of a session.
    pub is_user_to_user: bool,
    /// Whether SPNEGO is around it, as browsers send it.
    pub is_negotiated: bool,
}

impl Token {
    /// A good token that `client` sends at the time `sent`, with a ticket for the years around it.
    #[must_use]
    pub fn new(client: &str, sent: &str) -> Self {
        Self {
            client: client.to_owned(),
            realm: REALM.to_owned(),
            sender: client.to_owned(),
            service: SERVICE.to_owned(),
            version: VERSION,
            flags: 0,
            between: String::new(),
            start: "20000101000000Z".to_owned(),
            end: "20990101000000Z".to_owned(),
            sent: sent.to_owned(),
            number: NUMBER.fetch_add(1, Ordering::Relaxed),
            checksum: 0x8003,
            is_user_to_user: false,
            is_negotiated: true,
        }
    }

    /// What the client sends, before base64.
    #[must_use]
    pub fn bytes(&self) -> Vec<u8> {
        let ticket = sequence(&[
            (0, bits(self.flags)),
            (
                1,
                sequence(&[(0, integer(&[KIND])), (1, tagged(0x04, &SESSION_KEY))]),
            ),
            (2, text(&self.realm)),
            (3, name(&self.client)),
            (
                4,
                sequence(&[
                    (0, integer(&[1])),
                    (1, tagged(0x04, self.between.as_bytes())),
                ]),
            ),
            (5, time("19990101000000Z")),
            (6, time(&self.start)),
            (7, time(&self.end)),
        ]);
        let ticket = encrypted(&SERVICE_KEY, 2, &tagged(0x63, &ticket));
        let ticket = sequence(&[
            (0, integer(&[5])),
            (1, text(REALM)),
            (2, name(&self.service)),
            (3, sealed(Some(self.version), &ticket)),
        ]);
        let [high, low] = self.checksum.to_be_bytes();
        let checksum = [(0, integer(&[0, high, low])), (1, tagged(0x04, &[0; 24]))];
        let authenticator = sequence(&[
            (0, integer(&[5])),
            (1, text(&self.realm)),
            (2, name(&self.sender)),
            (3, sequence(&checksum)),
            (4, integer(&[&[0], &self.number.to_be_bytes()[..]].concat())),
            (5, time(&self.sent)),
        ]);
        let authenticator = encrypted(&SESSION_KEY, 11, &tagged(0x62, &authenticator));
        let options = if self.is_user_to_user { 1 << 30 } else { 0 };
        let request = sequence(&[
            (0, integer(&[5])),
            (1, integer(&[14])),
            (2, bits(options)),
            (3, tagged(0x61, &ticket)),
            (4, sealed(None, &authenticator)),
        ]);
        let id = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 1, 2, 2];
        let id = tagged(0x06, &id);
        let request = tagged(0x6e, &request);
        let token = tagged(0x60, &[&id, &[1, 0][..], &request].concat());
        if !self.is_negotiated {
            return token;
        }
        let offer = sequence(&[(0, tagged(0x30, &id)), (2, tagged(0x04, &token))]);
        let spnego = tagged(0x06, &[0x2b, 6, 1, 5, 5, 2]);
        tagged(0x60, &[spnego, tagged(0xa0, &offer)].concat())
    }
}

fn length(length: usize) -> [u8; 2] {
    u16::try_from(length).expect("a short value").to_be_bytes()
}

fn tagged(tag: u8, content: &[u8]) -> Vec<u8> {
    [&[tag, 0x82][..], &length(content.len()), content].concat()
}

/// The sequence of `members` behind their numbers.
fn sequence(members: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let member = |(number, content): &(u8, Vec<u8>)| tagged(0xa0 | number, content);
    let members: Vec<u8> = members.iter().flat_map(member).collect();
    tagged(0x30, &members)
}

fn integer(bytes: &[u8]) -> Vec<u8> {
    tagged(0x02, bytes)
}

fn bits(flags: u32) -> Vec<u8> {
    tagged(0x03, &[&[0], &flags.to_be_bytes()[..]].concat())
}

fn text(text: &str) -> Vec<u8> {
    tagged(0x1b, text.as_bytes())
}

fn time(time: &str) -> Vec<u8> {
    tagged(0x18, time.as_bytes())
}

fn name(name: &str) -> Vec<u8> {
    let parts: Vec<u8> = name.split('/').flat_map(text).collect();
    sequence(&[(0, integer(&[1])), (1, tagged(0x30, &parts))])
}

fn sealed(version: Option<u8>, encrypted: &[u8]) -> Vec<u8> {
    let version = version.map(|version| (1, integer(&[version])));
    let members = [
        Some((0, integer(&[KIND]))),
        version,
        Some((2, tagged(0x04, encrypted))),
    ];
    let members: Vec<_> = members.into_iter().flatten().collect();
    sequence(&members)
}

/// `content` encrypted with a key that `key` stands for, for the purpose `usage`, behind a block that should be random.
fn encrypted(key: &[u8], usage: u8, content: &[u8]) -> Vec<u8> {
    let derived = |purpose: u8, length: u16| {
        let [high, low] = (length * 8).to_be_bytes();
        let input = [0, 0, 0, 1, 0, 0, 0, usage, purpose, 0, 0, 0, high, low];
        let whole = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA384, key), &input);
        whole.as_ref()[..usize::from(length)].to_vec()
    };
    let cipher = Aes256::new_from_slice(&derived(0xaa, 32)).expect("32 bytes");
    let content = [&[3; 16], content].concat();
    let mut blocks: Vec<[u8; 16]> = Vec::new();
    let mut before = [0; 16];
    for chunk in content.chunks(16) {
        for (byte, text) in before.iter_mut().zip(chunk) {
            *byte ^= text;
        }
        let mut block = Block::from(before);
        cipher.encrypt_block(&mut block);
        before = block.into();
        blocks.push(before);
    }
    // Ciphertext stealing: the last two blocks change places, and what is too much is cut off.
    let last = blocks.len() - 1;
    blocks.swap(last - 1, last);
    let mut sealed = blocks.concat();
    sealed.truncate(content.len());
    let signed = [&[0; 16], &sealed[..]].concat();
    let sum = hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA384, &derived(0x55, 24)),
        &signed,
    );
    sealed.extend_from_slice(&sum.as_ref()[..24]);
    sealed
}
