//! The character encoding of a dictionary, which its affix file names with `SET`.

use encoding_rs::Encoding;

use crate::error::Error;

/// How the bytes of a dictionary are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Charset {
    /// ISO 8859-1, where each byte is the character of that number. The default.
    Latin1,
    Other(&'static Encoding),
}

impl Charset {
    pub fn named(name: &str) -> Result<Self, Error> {
        let label = match name {
            "microsoft-cp1251" => "windows-1251",
            "TIS620-2533" => "TIS-620",
            _ => name,
        };
        // `ISO8859-2` is how Hunspell writes `ISO-8859-2`.
        let label = label
            .to_ascii_lowercase()
            .replacen("iso8859", "iso-8859", 1);
        if label == "iso-8859-1" {
            return Ok(Self::Latin1);
        }
        Encoding::for_label(label.as_bytes())
            .map(Self::Other)
            .ok_or_else(|| Error::new(format!("Unknown encoding: {name}")))
    }

    pub fn decode(self, bytes: &[u8]) -> String {
        match self {
            Self::Latin1 => bytes.iter().copied().map(char::from).collect(),
            Self::Other(encoding) => encoding.decode_without_bom_handling(bytes).0.into_owned(),
        }
    }
}
