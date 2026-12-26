//! Reading what Kerberos encrypts with AES (RFC 3961, RFC 3962 and RFC 8009). Nothing is returned that its checksum does not
//! fit. The older algorithms, RC4 and DES, are not here: they are broken, and today's servers have them off.

use std::fmt;

use aes::{
    Aes128, Aes256, Block,
    cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit},
};
use ring::hmac;

const BLOCK: usize = 16;

/// What a derived key is for, as the last byte of the constant that it is derived with.
const ENCRYPTION: u8 = 0xaa;
const INTEGRITY: u8 = 0x55;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `aes128-cts-hmac-sha1-96` and `aes256-cts-hmac-sha1-96`
    Sha1,
    /// `aes128-cts-hmac-sha256-128`
    Sha256,
    /// `aes256-cts-hmac-sha384-192`
    Sha384,
}

/// A key of a service or a session.
#[derive(Clone, PartialEq, Eq)]
pub struct Key {
    kind: Kind,
    bytes: Vec<u8>,
}

/// Never the key.
impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Key({:?}, {} bits)", self.kind, self.bytes.len() * 8)
    }
}

impl Key {
    /// The key `bytes` of the encryption type `number` (RFC 3961 §8). `None` for one that is not supported.
    pub fn new(number: i64, bytes: &[u8]) -> Option<Self> {
        let (kind, length) = match number {
            17 => (Kind::Sha1, 16),
            18 => (Kind::Sha1, 32),
            19 => (Kind::Sha256, 16),
            20 => (Kind::Sha384, 32),
            _ => return None,
        };
        (bytes.len() == length).then(|| Self {
            kind,
            bytes: bytes.to_vec(),
        })
    }

    /// The text of `message`, which was encrypted for the purpose `usage` (RFC 4120 §7.5.1). `None` if this is not the key.
    pub fn decrypt(&self, usage: u32, message: &[u8]) -> Option<Vec<u8>> {
        let checksum = match self.kind {
            Kind::Sha1 => 12,
            Kind::Sha256 => 16,
            Kind::Sha384 => 24,
        };
        let (encrypted, checksum) =
            message.split_at_checked(message.len().checked_sub(checksum)?)?;
        if encrypted.len() < BLOCK {
            return None;
        }
        let [encryption, integrity] =
            [ENCRYPTION, INTEGRITY].map(|purpose| self.derived(usage, purpose));
        let fits = |algorithm, signed: &[u8]| {
            let whole = hmac::sign(&hmac::Key::new(algorithm, &integrity), signed);
            let part = whole.as_ref().get(..checksum.len());
            part.is_some_and(|part| subtle::ConstantTimeEq::ct_eq(part, checksum).into())
        };
        let cipher = Cipher::new(&encryption);
        let text = match self.kind {
            Kind::Sha1 => {
                let text = cipher.decrypt(encrypted);
                fits(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &text).then_some(text)
            }
            // The checksum is that of the start value, which is zero, and what is encrypted.
            Kind::Sha256 | Kind::Sha384 => {
                let algorithm = match self.kind {
                    Kind::Sha256 => hmac::HMAC_SHA256,
                    _ => hmac::HMAC_SHA384,
                };
                let signed = [&[0; BLOCK], encrypted].concat();
                fits(algorithm, &signed).then(|| cipher.decrypt(encrypted))
            }
        };
        // The first block is random.
        text.map(|text| text[BLOCK..].to_vec())
    }

    /// The key for the purpose `purpose` within `usage` that this key stands for.
    fn derived(&self, usage: u32, purpose: u8) -> Vec<u8> {
        let [a, b, c, d] = usage.to_be_bytes();
        let constant = [a, b, c, d, purpose];
        let algorithm = match self.kind {
            Kind::Sha1 => {
                // RFC 3961 §5.1: the constant, encrypted again and again.
                let cipher = Cipher::new(&self.bytes);
                let mut block = folded(constant);
                let mut derived = Vec::new();
                while derived.len() < self.bytes.len() {
                    block = cipher.encrypted(block);
                    derived.extend_from_slice(&block);
                }
                return derived;
            }
            Kind::Sha256 => hmac::HMAC_SHA256,
            Kind::Sha384 => hmac::HMAC_SHA384,
        };
        // RFC 8009 §3 and §5: the key for the checksum is as long as the checksum.
        let length: u8 = match (self.kind, purpose) {
            (Kind::Sha256, _) => 16,
            (_, ENCRYPTION) => 32,
            _ => 24,
        };
        let bits = (u32::from(length) * 8).to_be_bytes();
        let input = [&[0, 0, 0, 1], &constant[..], &[0], &bits].concat();
        let whole = hmac::sign(&hmac::Key::new(algorithm, &self.bytes), &input);
        whole.as_ref()[..usize::from(length)].to_vec()
    }
}

enum Cipher {
    Aes128(Box<Aes128>),
    Aes256(Box<Aes256>),
}

impl Cipher {
    /// With `key` of 16 or 32 bytes.
    fn new(key: &[u8]) -> Self {
        if let Ok(key) = <[u8; 32]>::try_from(key) {
            return Self::Aes256(Box::new(Aes256::new(&key.into())));
        }
        let mut short = [0; 16];
        short.copy_from_slice(key);
        Self::Aes128(Box::new(Aes128::new(&short.into())))
    }

    fn encrypted(&self, block: [u8; BLOCK]) -> [u8; BLOCK] {
        let mut block = Block::from(block);
        match self {
            Self::Aes128(cipher) => cipher.encrypt_block(&mut block),
            Self::Aes256(cipher) => cipher.encrypt_block(&mut block),
        }
        block.into()
    }

    fn decrypted(&self, block: [u8; BLOCK]) -> [u8; BLOCK] {
        let mut block = Block::from(block);
        match self {
            Self::Aes128(cipher) => cipher.decrypt_block(&mut block),
            Self::Aes256(cipher) => cipher.decrypt_block(&mut block),
        }
        block.into()
    }

    /// The text of `encrypted`, of one block at least, in CBC mode with ciphertext stealing (RFC 3962 §5): the last two blocks are
    /// swapped, and the last one is cut to the length of the text.
    fn decrypt(&self, encrypted: &[u8]) -> Vec<u8> {
        let mut blocks: Vec<[u8; BLOCK]> = Vec::new();
        let mut last = 0;
        for chunk in encrypted.chunks(BLOCK) {
            let mut block = [0; BLOCK];
            block[..chunk.len()].copy_from_slice(chunk);
            last = chunk.len();
            blocks.push(block);
        }
        if let [.., swapped, cut] = blocks.as_mut_slice() {
            // What was cut off is in the text of the block that was encrypted last.
            let text = self.decrypted(*swapped);
            cut[last..].copy_from_slice(&text[last..]);
            std::mem::swap(swapped, cut);
        }
        let mut before = [0; BLOCK];
        let mut text = Vec::with_capacity(blocks.len() * BLOCK);
        for block in blocks {
            let plain = self.decrypted(block);
            text.extend(plain.iter().zip(before).map(|(byte, before)| byte ^ before));
            before = block;
        }
        text.truncate(encrypted.len());
        text
    }
}

/// `constant` folded to the length of a block (RFC 3961 §5.1): copies of it, each turned 13 bits further to the right, added
/// up with the carry going round.
fn folded(constant: [u8; 5]) -> [u8; BLOCK] {
    // The least common multiple of 5 and 16.
    const LENGTH: usize = 80;
    let bit = |at: usize| constant[at / 8 % 5] >> (7 - at % 8) & 1;
    let copies: Vec<u8> = (0..LENGTH)
        .map(|byte| {
            let turned = byte / constant.len() * 13;
            let bits = constant.len() * 8;
            (0..8).fold(0, |value, at| {
                let from = (byte % constant.len() * 8 + at + bits * 13 - turned) % bits;
                value << 1 | bit(from)
            })
        })
        .collect();
    let sum = copies.chunks(BLOCK).fold(0_u128, |sum, chunk| {
        let mut block = [0; BLOCK];
        block.copy_from_slice(chunk);
        let (sum, carry) = sum.overflowing_add(u128::from_be_bytes(block));
        // After a carry there is room for the one that goes round.
        sum + u128::from(carry)
    });
    sum.to_be_bytes()
}

#[cfg(test)]
mod tests;
