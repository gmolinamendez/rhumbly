#![allow(clippy::expect_used)]

use rhumbly_protocol::{
    Capability, ClientInfo, HelloRequest, ProtocolError, ServerInfo, ct_eq, validate_token,
};

#[test]
fn handshake_accepts_only_the_supported_protocol_version() {
    let hello = |protocol_version| HelloRequest {
        protocol_version,
        client: ClientInfo {
            name: "test-client".to_owned(),
            version: "1.0".to_owned(),
        },
    };
    let server = || ServerInfo {
        name: "rhumbly".to_owned(),
        version: "1.0".to_owned(),
        capabilities: vec![Capability::Cancel],
    };

    let negotiated = hello(1).negotiate(server()).expect("matching version");
    assert_eq!(negotiated.protocol_version, 1);
    assert_eq!(negotiated.server, server());
    for received in [0, 2, u32::MAX] {
        assert!(matches!(
            hello(received).negotiate(server()),
            Err(ProtocolError::UnsupportedVersion {
                received: actual,
                supported: 1,
            }) if actual == received
        ));
    }
}

#[test]
fn authentication_requires_minimum_token_length() {
    assert!(validate_token(&[b'a'; 31]).is_err());
    assert!(validate_token(&[b'a'; 32]).is_ok());
}

#[test]
fn authentication_rejects_token_bytes_outside_the_url_safe_alphabet() {
    let mut token = [b'a'; 32];
    token[0] = b'-';
    token[1] = b'_';
    assert!(validate_token(&token).is_ok());

    for invalid in [b'=', b'\n', 0xff] {
        token[1] = invalid;
        assert!(matches!(
            validate_token(&token),
            Err(ProtocolError::InvalidToken)
        ));
    }
}

#[test]
fn token_comparison_requires_full_byte_equality() {
    let expected = [b'a'; 32];
    assert!(ct_eq(&expected, &expected));
    assert!(!ct_eq(&expected, &expected[..31]));

    for position in [0, 31] {
        let mut received = expected;
        received[position] = b'b';
        assert!(!ct_eq(&expected, &received));
    }
}
