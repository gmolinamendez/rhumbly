#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;
use rhumbly_eval::scip::{PositionEncoding, byte_range, decode, symbol};

const SYNTHETIC_TEXT_BYTES: usize = 4096;
const ENCODINGS: [PositionEncoding; 5] = [
    PositionEncoding::Unspecified,
    PositionEncoding::Utf8,
    PositionEncoding::Utf16,
    PositionEncoding::Utf32,
    PositionEncoding::Unknown,
];

fuzz_target!(|data: &[u8]| {
    let Ok(index) = decode(data) else {
        return;
    };
    let text = String::from_utf8_lossy(&data[..data.len().min(SYNTHETIC_TEXT_BYTES)]);
    for document in &index.documents {
        for occurrence in &document.occurrences {
            let _ = symbol::parse(occurrence.symbol);
            if let Some(range) = &occurrence.range {
                for encoding in ENCODINGS {
                    let _ = byte_range(&text, range, encoding);
                }
            }
        }
    }
});
