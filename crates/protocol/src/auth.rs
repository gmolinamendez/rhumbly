use std::hint::black_box;

use crate::ProtocolError;

pub const MIN_TOKEN_BYTES: usize = 32;

/// Compare token bytes with a content-independent loop for equal-length inputs.
/// Token length is public. The optimizer barrier is best effort on the target compiler.
pub fn ct_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0;
    for (&left, &right) in left.iter().zip(right) {
        difference |= black_box(left ^ right);
    }
    black_box(difference) == 0
}

/// Accept the unpadded URL-safe alphabet, which includes hexadecimal tokens.
/// Callers also need to generate session tokens with sufficient random entropy.
pub fn validate_token(token: &[u8]) -> Result<(), ProtocolError> {
    if token.len() < MIN_TOKEN_BYTES
        || !token
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(ProtocolError::InvalidToken);
    }
    Ok(())
}
