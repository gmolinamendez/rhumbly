#![allow(clippy::expect_used)]

mod relationships;
mod typed_ranges;

use proptest::{prelude::*, test_runner::RngSeed};

use super::{
    LIMITS, Limits, PositionEncoding, ScipError, byte_range, decode, decode_within, symbol,
};

pub(super) fn bytes_field(tag: u8, value: &[u8], output: &mut Vec<u8>) {
    output.push(tag << 3 | 2);
    write_varint(value.len() as u64, output);
    output.extend_from_slice(value);
}

pub(super) fn int_field(tag: u8, value: u32, output: &mut Vec<u8>) {
    output.push(tag << 3);
    write_varint(u64::from(value), output);
}

fn write_varint(mut value: u64, output: &mut Vec<u8>) {
    while value >= 128 {
        output.push(u8::try_from(value & 127).expect("low seven bits") | 128);
        value >>= 7;
    }
    output.push(u8::try_from(value).expect("low seven bits"));
}

pub(super) fn occurrence(range: &[u32], symbol: &str, roles: u32, packed: bool) -> Vec<u8> {
    let mut output = Vec::new();
    push_range(1, range, packed, &mut output);
    bytes_field(2, symbol.as_bytes(), &mut output);
    int_field(3, roles, &mut output);
    output
}

pub(super) fn push_range(tag: u8, range: &[u32], packed: bool, output: &mut Vec<u8>) {
    if packed {
        let mut values = Vec::new();
        for value in range {
            write_varint(u64::from(*value), &mut values);
        }
        bytes_field(tag, &values, output);
    } else {
        for value in range {
            int_field(tag, *value, output);
        }
    }
}

pub(super) fn document(path: &str, encoding: u32, occurrences: &[Vec<u8>]) -> Vec<u8> {
    let mut document = Vec::new();
    bytes_field(1, path.as_bytes(), &mut document);
    for occurrence in occurrences {
        bytes_field(2, occurrence, &mut document);
    }
    bytes_field(4, b"rust", &mut document);
    int_field(6, encoding, &mut document);
    document
}

pub(super) fn minimal_index(document: &[u8]) -> Vec<u8> {
    let mut output = Vec::new();
    bytes_field(2, document, &mut output);
    output
}

#[test]
fn decodes_metadata_and_skips_unknown_wire_fields() {
    let document = document("src/lib.rs", 2, &[]);
    let mut tool = Vec::new();
    bytes_field(1, b"rust-analyzer", &mut tool);
    bytes_field(2, b"1.100", &mut tool);
    let mut metadata = Vec::new();
    bytes_field(2, &tool, &mut metadata);
    bytes_field(3, b"file:///work", &mut metadata);
    int_field(4, 1, &mut metadata);

    let mut bytes = vec![0x21, 0, 0, 0, 0, 0, 0, 0, 0, 0x2d, 0, 0, 0, 0];
    int_field(10, 150, &mut bytes);
    bytes_field(3, b"ignored external symbol", &mut bytes);
    bytes_field(1, &metadata, &mut bytes);
    bytes_field(2, &document, &mut bytes);

    let index = decode(&bytes).expect("valid index");
    assert_eq!(index.metadata.tool_name, "rust-analyzer");
    assert_eq!(index.metadata.tool_version, "1.100");
    assert_eq!(index.metadata.project_root, "file:///work");
    assert_eq!(index.metadata.text_document_encoding, 1);
    assert_eq!(index.documents.len(), 1);
    let document = &index.documents[0];
    assert_eq!(document.relative_path, "src/lib.rs");
    assert_eq!(document.language, "rust");
    assert_eq!(document.position_encoding, PositionEncoding::Utf16);
}

#[test]
fn rejects_malformed_protobuf_fields() {
    let cases: &[(&str, &[u8])] = &[
        ("truncated varint", &[0x80]),
        ("overlong varint", &[0x80; 11]),
        (
            "overflowing varint",
            &[0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 2],
        ),
        ("truncated message", &[0x12, 4, 0]),
        ("start group", &[0x23]),
        ("end group", &[0x24]),
        ("invalid UTF-8", &[0x12, 3, 0x0a, 1, 0xff]),
    ];

    for (name, bytes) in cases {
        assert!(decode(bytes).is_err(), "{name}");
    }
}

#[test]
fn rejects_strings_above_the_decoder_limit() {
    let path = "a".repeat(64 * 1024 + 1);
    let input = minimal_index(&document(&path, 1, &[]));
    assert!(matches!(decode(&input), Err(ScipError::Limit(_))));
}

#[test]
fn enforces_input_document_and_total_occurrence_limits() {
    let occurrences = [occurrence(&[0, 0, 1], "local 1", 1, false)];
    let one = document("a.rs", 1, &occurrences);
    let mut input = Vec::new();
    bytes_field(2, &one, &mut input);
    bytes_field(2, &one, &mut input);

    let small = |limits: Limits| decode_within(&input, limits).map(|index| index.documents.len());
    assert_eq!(small(LIMITS).expect("within limits"), 2);
    assert!(matches!(
        small(Limits {
            input: input.len() - 1,
            ..LIMITS
        }),
        Err(ScipError::Limit("input"))
    ));
    assert!(matches!(
        small(Limits {
            documents: 1,
            ..LIMITS
        }),
        Err(ScipError::Limit("document count"))
    ));
    assert!(matches!(
        small(Limits {
            total_occurrences: 1,
            ..LIMITS
        }),
        Err(ScipError::Limit("total occurrences"))
    ));
}

#[test]
fn retains_occurrences_with_invalid_ranges_for_exclusion_accounting() {
    let occurrences = [
        occurrence(&[0, 7], "local 1", 1, false),
        occurrence(&[0, 1, 2, 3, 4], "local 2", 1, true),
        occurrence(&[0, 1, u32::MAX], "local 3", 1, true),
    ];
    let input = minimal_index(&document("src/lib.rs", 1, &occurrences));
    let index = decode(&input).expect("document survives invalid ranges");
    assert_eq!(index.documents[0].occurrences.len(), 3);
    assert!(
        index.documents[0]
            .occurrences
            .iter()
            .all(|item| item.range.is_none())
    );
}

#[test]
fn parses_scip_symbols_from_supported_indexers() {
    let cases = [
        "rust-analyzer cargo bytes 1.12.2 buf/buf_impl/Buf#remaining().",
        "rust-analyzer cargo bytes 1.12.2 bytes/impl#[Bytes][`From<Box<[u8]>>`]from().",
        "local 3",
        "scip-dotnet nuget Polly 8.0.0 Polly/ResiliencePipeline#Execute(+1).",
        "scip-php composer vendor/package 1.0 Vendor/Package/Foo#bar().",
        "scip-dotnet nuget Package  Name 1.0 Root/`A``B`#",
    ];
    for input in cases {
        assert!(symbol::parse(input).is_ok(), "{input}");
    }
    let escaped = symbol::parse("scip-dotnet nuget Package  Name 1.0 Root/`A``B`#")
        .expect("escaped global symbol");
    assert!(matches!(
        escaped,
        symbol::Symbol::Global(descriptors)
            if descriptors[1].name == "A`B" && descriptors[1].kind == symbol::DescriptorKind::Type
    ));
    assert_eq!(symbol::parse("local 3"), Ok(symbol::Symbol::Local("3")));

    for input in [
        "",
        "local ",
        " composer vendor/package 1.0 Foo#",
        "scip-php composer vendor/package  Foo#",
        "scip-php composer vendor/package 1.0 Unclosed(",
        "scip-dotnet nuget Polly 8.0.0 `unclosed#",
    ] {
        assert!(symbol::parse(input).is_err(), "{input}");
    }
}

#[test]
fn rejects_ambiguous_encoding_and_offsets_inside_characters() {
    let text = "éabc";
    assert!(matches!(
        byte_range(text, &[0, 2, 3], PositionEncoding::Unspecified),
        Err(super::PositionError::Ambiguous)
    ));
    assert!(byte_range(text, &[0, 1, 2], PositionEncoding::Utf8).is_err());
    assert!(byte_range("😀x", &[0, 1, 2], PositionEncoding::Utf16).is_err());
}

#[test]
fn rejects_positions_on_lines_above_the_length_limit() {
    let long = "a".repeat(256 * 1024 + 1);
    for encoding in [
        PositionEncoding::Utf8,
        PositionEncoding::Utf16,
        PositionEncoding::Utf32,
    ] {
        assert_eq!(
            byte_range(&long, &[0, 0, 1], encoding),
            Err(super::PositionError::Invalid)
        );
    }
    let limit = "a".repeat(256 * 1024);
    assert_eq!(
        byte_range(&limit, &[0, 0, 1], PositionEncoding::Utf8),
        Ok(0..1)
    );
}

#[test]
fn maps_multiline_positions_with_crlf_to_utf8_bytes() {
    let text = "a\r\n😀foo\n";
    assert_eq!(
        byte_range(text, &[0, 1, 1, 2], PositionEncoding::Utf16).expect("valid range"),
        1..7
    );
}

proptest! {
    #![proptest_config(ProptestConfig { rng_seed: RngSeed::Fixed(0x51ce_0007), ..ProptestConfig::default() })]

    #[test]
    fn round_trips_packed_and_unpacked_ranges(
        prefix in "[A-Za-z0-9]{1,24}",
        line in 0..i32::MAX as u32,
        start in 0..i32::MAX as u32,
        end in 0..i32::MAX as u32,
        multiline in any::<bool>(),
        roles in 0..128u32,
    ) {
        let symbol = format!("rust-analyzer cargo bytes 1.12.2 {prefix}.");
        let range = if multiline { vec![line, start, line + 1, end] } else { vec![line, start.min(end), start.max(end)] };
        let mut occurrences = [
            occurrence(&range, &symbol, roles, false),
            occurrence(&range, &symbol, roles, true),
        ];
        push_range(7, &range, false, &mut occurrences[0]);
        push_range(7, &range, true, &mut occurrences[1]);
        let input = minimal_index(&document("src/lib.rs", 1, &occurrences));
        let index = decode(&input).expect("valid encoded index");

        prop_assert_eq!(index.documents[0].occurrences.len(), 2);
        for item in &index.documents[0].occurrences {
            prop_assert_eq!(item.range.as_deref(), Some(range.as_slice()));
            prop_assert_eq!(item.enclosing_range.as_deref(), Some(range.as_slice()));
            prop_assert_eq!(item.symbol, symbol.as_str());
            prop_assert_eq!(item.symbol_roles, u64::from(roles));
        }
    }

    #[test]
    fn ascii_offsets_agree_across_encodings(line in "[ -~]{0,64}") {
        let end = u32::try_from(line.len()).expect("small ASCII line");
        for encoding in [PositionEncoding::Unspecified, PositionEncoding::Utf8, PositionEncoding::Utf16, PositionEncoding::Utf32] {
            prop_assert_eq!(byte_range(&line, &[0, 0, end], encoding), Ok(0..line.len()));
        }
    }

    #[test]
    fn unicode_positions_map_to_prefix_byte_length(
        prefix in prop::collection::vec(any::<char>().prop_filter("single line", |&c| c != '\n'), 0..32),
        suffix in "[A-Za-z]{1,16}",
    ) {
        let prefix: String = prefix.into_iter().collect();
        let text = format!("{prefix}{suffix}");
        for (encoding, offset) in [
            (PositionEncoding::Utf8, prefix.len()),
            (PositionEncoding::Utf16, prefix.encode_utf16().count()),
            (PositionEncoding::Utf32, prefix.chars().count()),
        ] {
            let offset = u32::try_from(offset).expect("small prefix");
            prop_assert_eq!(byte_range(&text, &[0, offset, offset + 1], encoding), Ok(prefix.len()..prefix.len() + 1));
        }
    }
}
