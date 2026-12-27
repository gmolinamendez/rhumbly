//! Unpadded URL-safe base64 (RFC 4648 section 5) with strict, canonical decoding.

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Encodes bytes without padding.
pub(crate) fn encode(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let mut group = [0_u8; 3];
        group[..chunk.len()].copy_from_slice(chunk);
        let value = u32::from_be_bytes([0, group[0], group[1], group[2]]);
        for index in 0..=chunk.len() {
            let shift = 18 - 6 * index;
            text.push(char::from(ALPHABET[((value >> shift) & 63) as usize]));
        }
    }
    text
}

/// Decodes unpadded base64url. Rejects padding, foreign characters, impossible lengths and
/// non-canonical trailing bits, so every byte string has exactly one accepted spelling.
pub(crate) fn decode(text: &str) -> Option<Vec<u8>> {
    if text.len() % 4 == 1 {
        return None;
    }
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3 + 2);
    let mut accumulator = 0_u32;
    let mut bits = 0_u32;
    for character in text.bytes() {
        let value = ALPHABET.iter().position(|&letter| letter == character)?;
        accumulator = (accumulator << 6) | u32::try_from(value).ok()?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push(u8::try_from((accumulator >> bits) & 0xff).ok()?);
        }
    }
    (accumulator & ((1 << bits) - 1) == 0).then_some(bytes)
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_tail_length() {
        for length in 0..40_u8 {
            let bytes: Vec<u8> = (0..length).map(|value| value.wrapping_mul(37)).collect();
            assert_eq!(decode(&encode(&bytes)), Some(bytes));
        }
    }

    #[test]
    fn rejects_padding_foreign_characters_and_noncanonical_tails() {
        assert_eq!(decode("QQ=="), None);
        assert_eq!(decode("QQ+/"), None);
        assert_eq!(decode("Q"), None);
        assert_eq!(decode("QR"), None);
        assert_eq!(decode("QQ"), Some(vec![b'A']));
    }
}
