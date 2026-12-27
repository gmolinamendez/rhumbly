#![allow(clippy::expect_used)]

use std::io::Cursor;

use proptest::prelude::*;
use rhumbly_protocol::{
    CodecLimits, Envelope, ProtocolError, RequestId, RequestOperation, RequestOptions,
    RequestPayload, ResponseOperation, ResponsePayload, ResponseResult, read_content_length,
    read_jsonl, write_content_length, write_jsonl,
};

#[test]
fn both_codecs_preserve_request_response_and_cancel_sequence() {
    let id = RequestId::text("job-1").expect("valid request id");
    let envelopes = [
        Envelope::Request {
            id: id.clone(),
            options: RequestOptions::default(),
            payload: RequestPayload {
                schema_version: 1,
                operation: RequestOperation::Ping,
            },
        },
        Envelope::Response {
            id: id.clone(),
            snapshot: None,
            result: ResponseResult::Ok {
                payload: ResponsePayload {
                    schema_version: 1,
                    operation: ResponseOperation::Ping,
                },
            },
        },
        Envelope::Cancel { id },
    ];

    let limits = CodecLimits::default();
    type Writer = fn(&mut Vec<u8>, &Envelope, CodecLimits) -> Result<(), ProtocolError>;
    type Reader = fn(&mut Cursor<Vec<u8>>, CodecLimits) -> Result<Option<Envelope>, ProtocolError>;
    let codecs: [(Writer, Reader); 2] = [
        (write_content_length, read_content_length),
        (write_jsonl, read_jsonl),
    ];
    for (write, read) in codecs {
        let mut bytes = Vec::new();
        for envelope in &envelopes {
            write(&mut bytes, envelope, limits).expect("encode envelope");
        }
        let mut stream = Cursor::new(bytes);
        for envelope in &envelopes {
            assert_eq!(
                read(&mut stream, limits).expect("decode envelope").as_ref(),
                Some(envelope)
            );
        }
        assert_eq!(read(&mut stream, limits).expect("clean EOF"), None);
    }
}

#[test]
fn content_length_rejects_oversize_before_consuming_body() {
    let limits = CodecLimits {
        max_frame_bytes: 16,
        ..CodecLimits::default()
    };
    let header = b"Content-Length: 17\r\n\r\n";
    let bytes = [header.as_slice(), b"body-prefetch-test"].concat();
    let mut stream = Cursor::new(bytes);

    assert!(matches!(
        read_content_length(&mut stream, limits),
        Err(ProtocolError::FrameTooLarge { limit: 16 })
    ));
    assert_eq!(stream.position(), header.len() as u64);
}

#[test]
fn content_length_rejects_malformed_framing() {
    for bytes in [
        b"Content-Length: 1\r\nContent-Length: 1\r\n\r\n{}".as_slice(),
        b"Content-Length: xyz\r\n\r\n{}",
        b"Content-Length: 10\r\n\r\n{}",
    ] {
        assert!(
            read_content_length(&mut Cursor::new(bytes), CodecLimits::default()).is_err(),
            "accepted {bytes:?}"
        );
    }
}

#[test]
fn jsonl_rejects_oversized_frames() {
    let limits = CodecLimits {
        max_frame_bytes: 16,
        ..CodecLimits::default()
    };
    let mut stream = Cursor::new(b"01234567890123456\n");

    assert!(matches!(
        read_jsonl(&mut stream, limits),
        Err(ProtocolError::FrameTooLarge { limit: 16 })
    ));
}

#[test]
fn both_codecs_reject_unknown_envelope_fields() {
    let limits = CodecLimits::default();
    let envelope = Envelope::Cancel { id: 1_u64.into() };
    let mut json = serde_json::to_value(envelope).expect("serialize cancellation");
    json["unexpected"] = true.into();
    let body = serde_json::to_string(&json).expect("serialize unknown field");

    let framed = format!("Content-Length: {}\r\n\r\n{body}", body.len());
    assert!(read_content_length(&mut Cursor::new(framed), limits).is_err());

    let line = format!("{body}\n");
    assert!(read_jsonl(&mut Cursor::new(line), limits).is_err());
}

#[test]
fn content_length_enforces_header_limits_and_utf8_and_trailing_garbage() {
    let small_limits = CodecLimits {
        max_frame_bytes: 256,
        max_header_bytes: 32,
        max_header_lines: 2,
    };
    assert!(matches!(
        read_content_length(
            &mut Cursor::new(b"X-Long-Header: 12345678901234567890\r\n\r\n"),
            small_limits
        ),
        Err(ProtocolError::HeaderTooLarge)
    ));
    assert!(matches!(
        read_content_length(
            &mut Cursor::new(b"A: 1\r\nB: 2\r\nC: 3\r\n\r\n"),
            CodecLimits {
                max_header_bytes: 128,
                ..small_limits
            }
        ),
        Err(ProtocolError::HeaderTooLarge)
    ));

    let limits = CodecLimits::default();
    for bad in [
        b"\r\n{}".as_slice(),
        b"Content-Length: 2\n\n{}".as_slice(),
        b"Content-Length: +2\r\n\r\n{}".as_slice(),
        b"Content-Length: -2\r\n\r\n{}".as_slice(),
        b"Content-Length: 999999999999999999999999999999\r\n\r\n{}".as_slice(),
        b"Transfer-Encoding: chunked\r\nContent-Length: 2\r\n\r\n{}".as_slice(),
        b"NoColon\r\n\r\n{}".as_slice(),
        b"Content-Length: 2\r\n\r\n\xff\xfe".as_slice(),
        b"Content-Length: 25\r\n\r\n{\"type\":\"cancel\",\"id\":1}x".as_slice(),
    ] {
        assert!(
            read_content_length(&mut Cursor::new(bad), limits).is_err(),
            "accepted {bad:?}"
        );
    }

    let valid = b"Content-Type: application/json\r\ncontent-length: 24\r\n\r\n{\"type\":\"cancel\",\"id\":1}";
    assert_eq!(
        read_content_length(&mut Cursor::new(valid), limits).expect("valid framed cancel"),
        Some(Envelope::Cancel { id: 1_u64.into() })
    );
}

#[test]
fn jsonl_and_writers_reject_invalid_utf8_trailing_garbage_and_bad_limits() {
    let limits = CodecLimits::default();
    assert!(matches!(
        read_jsonl(&mut Cursor::new(b"\xff\n"), limits),
        Err(ProtocolError::InvalidUtf8(_))
    ));
    assert!(
        read_jsonl(
            &mut Cursor::new(b"{\"type\":\"cancel\",\"id\":1}garbage\n"),
            limits
        )
        .is_err()
    );
    assert!(read_jsonl(&mut Cursor::new(b"\n"), limits).is_err());
    assert_eq!(
        read_jsonl(
            &mut Cursor::new(b"{\"type\":\"cancel\",\"id\":1}\r\n"),
            limits
        )
        .expect("crlf"),
        Some(Envelope::Cancel { id: 1_u64.into() })
    );

    let zero_limits = CodecLimits {
        max_frame_bytes: 0,
        ..limits
    };
    assert!(matches!(
        read_jsonl(&mut Cursor::new(b"{}\n"), zero_limits),
        Err(ProtocolError::InvalidCodecLimits)
    ));
    let cancel = Envelope::Cancel { id: 1_u64.into() };
    let tiny = CodecLimits {
        max_frame_bytes: 8,
        ..limits
    };
    assert!(matches!(
        write_content_length(&mut Vec::new(), &cancel, tiny),
        Err(ProtocolError::FrameTooLarge { limit: 8 })
    ));
    assert!(matches!(
        write_jsonl(&mut Vec::new(), &cancel, tiny),
        Err(ProtocolError::FrameTooLarge { limit: 8 })
    ));
}

proptest! {
    #[test]
    fn arbitrary_bytes_either_decode_or_return_a_controlled_error(
        bytes in proptest::collection::vec(any::<u8>(), 0..1024),
    ) {
        let limits = CodecLimits {
            max_frame_bytes: 256,
            max_header_bytes: 128,
            max_header_lines: 4,
        };
        type Reader<'a> =
            fn(&mut Cursor<&'a [u8]>, CodecLimits) -> Result<Option<Envelope>, ProtocolError>;
        let readers: [Reader<'_>; 2] = [read_content_length, read_jsonl];
        for read in readers {
            let mut stream = Cursor::new(bytes.as_slice());
            match read(&mut stream, limits) {
                Ok(None) => prop_assert!(bytes.is_empty()),
                Ok(Some(_)) => prop_assert!(stream.position() > 0),
                Err(_) => {}
            }
        }
    }
}
