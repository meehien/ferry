//! File-name encodings for servers that store names in a legacy character
//! set (Latin-1, Windows-1251, Shift-JIS…). SFTP v3 sends names as raw
//! bytes; ShellShip works in UTF-8, so a codec converts at the protocol edge.

use std::sync::Arc;

pub trait Codec: Send + Sync {
    /// Server bytes → text.
    fn decode(&self, raw: &[u8]) -> String;
    /// Text → server bytes.
    fn encode(&self, text: &str) -> Vec<u8>;
}

/// A shareable codec, as kept in [`crate::ssh::Target`].
#[derive(Clone)]
pub struct NameCodec(pub Arc<dyn Codec>);

impl std::fmt::Debug for NameCodec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NameCodec")
    }
}

/// ISO-8859-1: every byte is the code point of the same value.
pub struct Latin1;

impl Codec for Latin1 {
    fn decode(&self, raw: &[u8]) -> String {
        raw.iter().map(|&b| b as char).collect()
    }
    fn encode(&self, text: &str) -> Vec<u8> {
        text.chars().map(|c| if (c as u32) < 256 { c as u8 } else { b'?' }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin1_round_trip() {
        let raw = b"caf\xe9 \xfcber.txt";
        let s = Latin1.decode(raw);
        assert_eq!(s, "café über.txt");
        assert_eq!(Latin1.encode(&s), raw);
    }
}
