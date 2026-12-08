//! iso-8859-1 <-> `String`: every byte is exactly one char (U+0000..U+00FF).

use std::fmt;

pub fn decode(bytes: &[u8]) -> String {
    if bytes.is_ascii() {
        // SAFETY-free fast path: ASCII is valid UTF-8
        return String::from_utf8(bytes.to_vec()).expect("ascii");
    }
    let mut s = String::with_capacity(bytes.len() + bytes.len() / 16);
    s.extend(bytes.iter().map(|&b| b as char));
    s
}

/// A char outside iso-8859-1 at char index `pos`.
#[derive(Debug, Clone)]
pub struct EncodeError {
    pub pos: usize,
    pub ch: char,
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "char {:?} (U+{:04X}) at {} is not representable in iso-8859-1", self.ch, self.ch as u32, self.pos)
    }
}
impl std::error::Error for EncodeError {}

pub fn encode(s: &str) -> Result<Vec<u8>, EncodeError> {
    if s.is_ascii() {
        return Ok(s.as_bytes().to_vec());
    }
    let mut out = Vec::with_capacity(s.len());
    for (pos, ch) in s.chars().enumerate() {
        let c = ch as u32;
        if c > 0xFF {
            return Err(EncodeError { pos, ch });
        }
        out.push(c as u8);
    }
    Ok(out)
}
