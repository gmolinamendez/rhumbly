#![allow(clippy::expect_used)]

use std::io::Cursor;

use proptest::prelude::*;
use rhumbly_protocol::{
    Capability, ClientInfo, CodecLimits, Envelope, ErrorCode, ErrorPayload, Freshness,
    HelloRequest, HelloResponse, MAX_REQUEST_BUDGET_BYTES, MAX_REQUEST_ID_BYTES, MAX_REQUEST_LIMIT,
    MAX_TIMEOUT_MS, PROTOCOL_VERSION, ProtocolError, RequestId, RequestOperation, RequestOptions,
    RequestPayload, ResponseOperation, ResponsePayload, ResponseResult, SCHEMA_VERSION, ServerInfo,
    SnapshotHeader, read_content_length, read_jsonl, write_content_length, write_jsonl,
};
use serde_json::{Value, json};

fn arb_request_id() -> impl Strategy<Value = RequestId> {
    prop_oneof![
        any::<u64>().prop_map(RequestId::from),
        proptest::collection::vec(b' '..=b'~', 1..=MAX_REQUEST_ID_BYTES).prop_map(|bytes| {
            let text = String::from_utf8(bytes).expect("ASCII printable is valid UTF-8");
            RequestId::text(text).expect("bounded printable ASCII request ID")
        }),
    ]
}

fn arb_non_empty_scope() -> impl Strategy<Value = String> {
    "[a-zA-Z0-9._/-]{1,32}"
}

fn arb_request_options() -> impl Strategy<Value = RequestOptions> {
    (
        proptest::option::of(arb_non_empty_scope()),
        proptest::option::of(arb_non_empty_scope()),
        any::<bool>(),
        proptest::option::of(1_u64..=MAX_TIMEOUT_MS),
        proptest::option::of(1_usize..=MAX_REQUEST_LIMIT),
        proptest::option::of(1_usize..=MAX_REQUEST_BUDGET_BYTES),
    )
        .prop_map(
            |(repo, rev, strict, timeout_ms, limit, budget)| RequestOptions {
                repo,
                rev,
                strict,
                timeout_ms,
                limit,
                budget,
            },
        )
}

fn arb_freshness() -> impl Strategy<Value = Freshness> {
    prop_oneof![
        Just(Freshness::Fresh),
        Just(Freshness::Partial),
        Just(Freshness::Stale),
        Just(Freshness::Unavailable),
    ]
}

fn arb_snapshot_header() -> impl Strategy<Value = SnapshotHeader> {
    (
        proptest::option::of(arb_non_empty_scope()),
        proptest::option::of(any::<u64>()),
        arb_freshness(),
        any::<bool>(),
    )
        .prop_map(
            |(revision, generation, freshness, strict_refused)| SnapshotHeader {
                revision,
                generation,
                freshness,
                strict_refused,
            },
        )
}

fn arb_capability() -> impl Strategy<Value = Capability> {
    prop_oneof![
        Just(Capability::Search),
        Just(Capability::Symbol),
        Just(Capability::Graph),
        Just(Capability::Context),
        Just(Capability::Impact),
        Just(Capability::Knowledge),
        Just(Capability::Application),
        Just(Capability::CrossRepo),
        Just(Capability::Watch),
        Just(Capability::Cancel),
    ]
}

fn arb_request_operation() -> impl Strategy<Value = RequestOperation> {
    prop_oneof![
        ("[a-z0-9-]{1,16}", "[0-9.]{1,16}").prop_map(|(name, version)| {
            RequestOperation::Hello(HelloRequest {
                protocol_version: PROTOCOL_VERSION,
                client: ClientInfo { name, version },
            })
        }),
        Just(RequestOperation::Ping),
        any::<bool>().prop_map(|coverage| RequestOperation::Status { coverage }),
        Just(RequestOperation::Index),
        ".{0,32}".prop_map(|query| RequestOperation::Search { query }),
        ".{0,32}".prop_map(|query| RequestOperation::Symbol { query }),
        ".{0,32}".prop_map(|symbol_id| RequestOperation::Refs { symbol_id }),
        (".{0,32}", proptest::option::of(0_u32..=10))
            .prop_map(|(symbol_id, depth)| RequestOperation::Callers { symbol_id, depth }),
        (".{0,32}", proptest::option::of(0_u32..=10))
            .prop_map(|(symbol_id, depth)| RequestOperation::Callees { symbol_id, depth }),
        ".{0,32}".prop_map(|task| RequestOperation::Context { task }),
        ".{0,32}".prop_map(|handle| RequestOperation::Expand { handle }),
        ".{0,32}".prop_map(|diff| RequestOperation::Impact { diff }),
        arb_request_id().prop_map(|id| RequestOperation::Cancel { id }),
    ]
}

fn arb_report() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(json!({ "ok": true })),
        "[a-zA-Z0-9 _-]{0,24}".prop_map(|msg| json!({ "summary": msg, "items": [1, 2] })),
    ]
}

fn arb_response_operation() -> impl Strategy<Value = ResponseOperation> {
    prop_oneof![
        (
            "[a-z0-9-]{1,16}",
            "[0-9.]{1,16}",
            proptest::collection::vec(arb_capability(), 0..=4),
        )
            .prop_map(|(name, version, capabilities)| {
                ResponseOperation::Hello(HelloResponse {
                    protocol_version: PROTOCOL_VERSION,
                    server: ServerInfo {
                        name,
                        version,
                        capabilities,
                    },
                })
            }),
        Just(ResponseOperation::Ping),
        arb_report().prop_map(|report| ResponseOperation::Status { report }),
        arb_report().prop_map(|report| ResponseOperation::Index { report }),
        arb_report().prop_map(|report| ResponseOperation::Search { report }),
        arb_report().prop_map(|report| ResponseOperation::Symbol { report }),
        arb_report().prop_map(|report| ResponseOperation::Refs { report }),
        arb_report().prop_map(|report| ResponseOperation::Callers { report }),
        arb_report().prop_map(|report| ResponseOperation::Callees { report }),
        arb_report().prop_map(|report| ResponseOperation::Context { report }),
        arb_report().prop_map(|report| ResponseOperation::Expand { report }),
        arb_report().prop_map(|report| ResponseOperation::Impact { report }),
        arb_request_id().prop_map(|id| ResponseOperation::Cancel { id }),
        arb_snapshot_header().prop_map(|snapshot| ResponseOperation::SnapshotChanged { snapshot }),
    ]
}

fn arb_error_code() -> impl Strategy<Value = ErrorCode> {
    prop_oneof![
        Just(ErrorCode::InvalidRequest),
        Just(ErrorCode::UnsupportedVersion),
        Just(ErrorCode::Unauthorized),
        Just(ErrorCode::StaleSnapshot),
        Just(ErrorCode::Timeout),
        Just(ErrorCode::Cancelled),
        Just(ErrorCode::LimitExceeded),
        Just(ErrorCode::NotFound),
        Just(ErrorCode::Internal),
    ]
}

fn arb_envelope() -> impl Strategy<Value = Envelope> {
    prop_oneof![
        (
            arb_request_id(),
            arb_request_options(),
            arb_request_operation()
        )
            .prop_map(|(id, options, operation)| Envelope::Request {
                id,
                options,
                payload: RequestPayload {
                    schema_version: SCHEMA_VERSION,
                    operation,
                },
            }),
        (
            arb_request_id(),
            proptest::option::of(arb_snapshot_header()),
            arb_response_operation(),
        )
            .prop_map(|(id, snapshot, operation)| Envelope::Response {
                id,
                snapshot,
                result: ResponseResult::Ok {
                    payload: ResponsePayload {
                        schema_version: SCHEMA_VERSION,
                        operation,
                    },
                },
            }),
        (
            arb_request_id(),
            proptest::option::of(arb_snapshot_header()),
            arb_error_code(),
            ".{0,32}",
            any::<bool>(),
        )
            .prop_map(
                |(id, snapshot, code, message, retryable)| Envelope::Response {
                    id,
                    snapshot,
                    result: ResponseResult::Error {
                        error: ErrorPayload {
                            code,
                            message,
                            retryable,
                        },
                    },
                }
            ),
        arb_response_operation().prop_map(|operation| Envelope::Notification {
            payload: ResponsePayload {
                schema_version: SCHEMA_VERSION,
                operation,
            },
        }),
        arb_request_id().prop_map(|id| Envelope::Cancel { id }),
    ]
}

proptest! {
    #[test]
    fn envelopes_round_trip_through_both_codecs(envelope in arb_envelope()) {
        let limits = CodecLimits::default();

        let mut framed = Vec::new();
        write_content_length(&mut framed, &envelope, limits).expect("encode Content-Length");
        let mut framed_cursor = Cursor::new(framed);
        prop_assert_eq!(
            read_content_length(&mut framed_cursor, limits).expect("decode Content-Length"),
            Some(envelope.clone())
        );
        prop_assert_eq!(read_content_length(&mut framed_cursor, limits).expect("EOF"), None);

        let mut jsonl = Vec::new();
        write_jsonl(&mut jsonl, &envelope, limits).expect("encode jsonl");
        let mut jsonl_cursor = Cursor::new(jsonl);
        prop_assert_eq!(
            read_jsonl(&mut jsonl_cursor, limits).expect("decode jsonl"),
            Some(envelope)
        );
        prop_assert_eq!(read_jsonl(&mut jsonl_cursor, limits).expect("EOF"), None);
    }
}

#[test]
fn request_id_and_options_enforce_hard_bounds() {
    assert!(RequestId::text("").is_err());
    assert!(RequestId::text("a".repeat(MAX_REQUEST_ID_BYTES + 1)).is_err());
    assert!(RequestId::text("bad\nid").is_err());
    assert!(RequestId::text("bad\x7fid").is_err());
    assert!(RequestId::text("a".repeat(MAX_REQUEST_ID_BYTES)).is_ok());

    let bad_options = [
        RequestOptions {
            repo: Some("   ".to_owned()),
            ..RequestOptions::default()
        },
        RequestOptions {
            repo: Some("bad\0repo".to_owned()),
            ..RequestOptions::default()
        },
        RequestOptions {
            rev: Some("x".repeat(4097)),
            ..RequestOptions::default()
        },
        RequestOptions {
            timeout_ms: Some(0),
            ..RequestOptions::default()
        },
        RequestOptions {
            timeout_ms: Some(MAX_TIMEOUT_MS + 1),
            ..RequestOptions::default()
        },
        RequestOptions {
            limit: Some(0),
            ..RequestOptions::default()
        },
        RequestOptions {
            limit: Some(MAX_REQUEST_LIMIT + 1),
            ..RequestOptions::default()
        },
        RequestOptions {
            budget: Some(0),
            ..RequestOptions::default()
        },
        RequestOptions {
            budget: Some(MAX_REQUEST_BUDGET_BYTES + 1),
            ..RequestOptions::default()
        },
    ];
    for options in bad_options {
        assert!(matches!(
            options.validate(),
            Err(ProtocolError::InvalidOption(_))
        ));
    }
}

#[test]
fn nested_unknown_fields_and_bad_versions_are_rejected() {
    let limits = CodecLimits::default();
    let bad_frames = [
        r#"{"type":"request","id":1,"options":{"extra":1},"payload":{"schema_version":1,"operation":"ping"}}"#,
        r#"{"type":"request","id":1,"payload":{"schema_version":1,"operation":"ping","extra":1}}"#,
        r#"{"type":"request","id":1,"payload":{"schema_version":2,"operation":"ping"}}"#,
        r#"{"type":"request","id":1,"payload":{"schema_version":1,"operation":{"hello":{"protocol_version":2,"client":{"name":"c","version":"1"}}}}}"#,
        r#"{"type":"response","id":1,"snapshot":{"revision":null,"generation":1,"freshness":"fresh","strict_refused":false,"extra":1},"result":{"status":"error","error":{"code":"internal","message":"m","retryable":false}}}"#,
        r#"{"type":"response","id":1,"snapshot":null,"result":{"status":"error","error":{"code":"internal","message":"m","retryable":false,"extra":1}}}"#,
    ];
    for json in bad_frames {
        let framed = format!("Content-Length: {}\r\n\r\n{json}", json.len());
        assert!(
            read_content_length(&mut Cursor::new(framed), limits).is_err(),
            "accepted {json}"
        );
        let line = format!("{json}\n");
        assert!(
            read_jsonl(&mut Cursor::new(line), limits).is_err(),
            "accepted {json}"
        );
    }
}
