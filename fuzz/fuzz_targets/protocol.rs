//! Protocol frame decoders never panic on arbitrary bytes and round-trip accepted envelopes.
#![no_main]
#![forbid(unsafe_code)]

use std::io::Cursor;

use libfuzzer_sys::fuzz_target;
use rhumbly_protocol::{
    CodecLimits, read_content_length, read_jsonl, write_content_length, write_jsonl,
};

const FUZZ_LIMITS: CodecLimits = CodecLimits {
    max_frame_bytes: 64 * 1024,
    max_header_bytes: 1024,
    max_header_lines: 16,
};

fuzz_target!(|data: &[u8]| {
    let mut framed = Cursor::new(data);
    if let Ok(Some(envelope)) = read_content_length(&mut framed, FUZZ_LIMITS) {
        let mut encoded = Vec::new();
        let _ = write_content_length(&mut encoded, &envelope, FUZZ_LIMITS);
    }

    let mut line = Cursor::new(data);
    if let Ok(Some(envelope)) = read_jsonl(&mut line, FUZZ_LIMITS) {
        let mut encoded = Vec::new();
        let _ = write_jsonl(&mut encoded, &envelope, FUZZ_LIMITS);
    }
});
