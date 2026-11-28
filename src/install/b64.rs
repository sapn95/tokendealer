//! Base64url, so that a command can be carried through a command line.

/// Text as base64url without padding (RFC 4648 section 5). The result is made
/// of `A-Z a-z 0-9 - _` only, which every [`Shell`](super::shell::Shell) reads as it is: this is
/// how a status line command is carried through a command line without any
/// quoting.
pub fn b64_encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len().div_ceil(3) * 4);
    for group in text.as_bytes().chunks(3) {
        let mut bits = 0u32;
        for &byte in group {
            bits = (bits << 8) | u32::from(byte);
        }
        // Three bytes side by side are 24 bits; a short last group is filled
        // up with zero bits.
        bits <<= 8 * (3 - group.len());
        // The 24 bits are four characters of six bits. A short group ends
        // after the last character that carries bits of the text.
        let sixes = [18, 12, 6, 0].map(|shift| ((bits >> shift) & 63) as u8);
        encoded.extend(sixes.iter().take(group.len() + 1).map(|&six| b64_char(six)));
    }
    encoded
}

/// The text that [`b64_encode`] wrote. `None` for anything it cannot have
/// written: a character outside the alphabet (padding included), a length
/// that no text encodes to, and bytes that are not UTF-8. The input comes
/// from a command line, so nothing about it is taken for granted.
pub fn b64_decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3 + 2);
    for group in text.as_bytes().chunks(4) {
        // One character alone carries six bits, which is less than a byte.
        if group.len() == 1 {
            return None;
        }
        let mut bits = 0u32;
        for &character in group {
            bits = (bits << 6) | u32::from(b64_value(character)?);
        }
        // Filled up to 24 bits, the group reads as three bytes, of which a
        // short group carries one fewer than it has characters.
        bits <<= 6 * (4 - group.len());
        let three = bits.to_be_bytes();
        bytes.extend(three.iter().skip(1).take(group.len() - 1));
    }
    String::from_utf8(bytes).ok()
}

/// The base64url character for a value of six bits.
fn b64_char(six: u8) -> char {
    let byte = match six {
        0..=25 => b'A' + six,
        26..=51 => b'a' + (six - 26),
        52..=61 => b'0' + (six - 52),
        62 => b'-',
        _ => b'_',
    };
    char::from(byte)
}

/// The six bits a base64url character stands for; `None` for any other byte.
fn b64_value(character: u8) -> Option<u8> {
    match character {
        b'A'..=b'Z' => Some(character - b'A'),
        b'a'..=b'z' => Some(character - b'a' + 26),
        b'0'..=b'9' => Some(character - b'0' + 52),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    }
}
