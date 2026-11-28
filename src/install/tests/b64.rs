//! Base64url.

use super::*;

/// The test vectors of RFC 4648 section 10, without their padding.
const RFC_4648: [(&str, &str); 7] = [
    ("", ""),
    ("f", "Zg"),
    ("fo", "Zm8"),
    ("foo", "Zm9v"),
    ("foob", "Zm9vYg"),
    ("fooba", "Zm9vYmE"),
    ("foobar", "Zm9vYmFy"),
];

#[test]
fn base64_encodes_the_test_vectors_of_rfc_4648() {
    for (text, encoded) in RFC_4648 {
        assert_eq!(b64_encode(text), encoded);
    }
}

#[test]
fn base64_decodes_the_test_vectors_of_rfc_4648() {
    for (text, encoded) in RFC_4648 {
        assert_eq!(b64_decode(encoded).as_deref(), Some(text));
    }
}

#[test]
fn base64_writes_62_and_63_with_the_url_safe_characters() {
    // The standard alphabet would end these in `+` and `/`.
    assert_eq!(b64_encode("~~~"), "fn5-");
    assert_eq!(b64_encode("???"), "Pz8_");
}

#[test]
fn base64_reads_the_url_safe_characters_as_62_and_63() {
    assert_eq!(b64_decode("fn5-").as_deref(), Some("~~~"));
    assert_eq!(b64_decode("Pz8_").as_deref(), Some("???"));
}

#[test]
fn base64_brings_back_text_of_every_byte_length_from_0_to_64() {
    for len in 0..=64 {
        let text = text_of(len);
        assert_eq!(b64_decode(&b64_encode(&text)), Some(text));
    }
}

#[test]
fn base64_without_padding_is_four_characters_for_every_three_bytes_rounded_up() {
    for len in 0..=64 {
        let encoded = b64_encode(&text_of(len));
        assert_eq!(encoded.len(), (len * 4).div_ceil(3), "{len} bytes");
    }
}

#[test]
fn base64_brings_back_text_that_is_not_ascii() {
    let text = "'/home/example-user/Büro/status ✓.sh' --label \"🚂 100%\"";
    assert_eq!(b64_decode(&b64_encode(text)).as_deref(), Some(text));
}

#[test]
fn base64_text_needs_no_quoting_in_any_shell() {
    for len in 1..=64 {
        let encoded = b64_encode(&text_of(len));
        for shell in SHELLS {
            assert_eq!(quote_arg(&encoded, shell).unwrap(), encoded);
        }
    }
}

#[test]
fn base64_with_a_character_outside_the_alphabet_is_refused() {
    for encoded in ["Zm+v", "Zm/v", "Zg==", "Zm 9v", "Zm9v\n", "Zmé"] {
        assert_eq!(b64_decode(encoded), None, "{encoded:?}");
    }
}

#[test]
fn base64_of_a_length_no_text_encodes_to_is_refused() {
    for encoded in ["Z", "Zm9vY", "Zm9vYmFyZ"] {
        assert_eq!(b64_decode(encoded), None, "{encoded}");
    }
}

#[test]
fn base64_of_bytes_that_are_not_utf8_is_refused() {
    // 0xff, and 0x80 without a byte that leads it.
    for encoded in ["_w", "gA"] {
        assert_eq!(b64_decode(encoded), None, "{encoded}");
    }
}

// read_text
