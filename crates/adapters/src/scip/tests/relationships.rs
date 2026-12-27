use super::super::{LIMITS, Limits, Relationship, ScipError, SymbolInformation};
use super::{
    bytes_field, decode, decode_within, document, int_field, minimal_index, occurrence, push_range,
};

fn relationship_wire(
    symbol: &str,
    is_reference: bool,
    is_implementation: bool,
    is_type_definition: bool,
) -> Vec<u8> {
    let mut output = Vec::new();
    bytes_field(1, symbol.as_bytes(), &mut output);
    if is_reference {
        int_field(2, 1, &mut output);
    }
    if is_implementation {
        int_field(3, 1, &mut output);
    }
    if is_type_definition {
        int_field(4, 1, &mut output);
    }
    int_field(5, 1, &mut output); // is_definition (ignored)
    output
}

fn symbol_info_wire(symbol: &str, relationships: &[Vec<u8>]) -> Vec<u8> {
    let mut output = Vec::new();
    bytes_field(1, symbol.as_bytes(), &mut output);
    bytes_field(3, b"doc comment", &mut output);
    for rel in relationships {
        bytes_field(4, rel, &mut output);
    }
    int_field(5, 6, &mut output);
    output
}

#[test]
fn decodes_enclosing_range_packed_unpacked_and_invalid() {
    let mut packed_valid = occurrence(&[1, 4, 10], "local 1", 0, true);
    push_range(7, &[0, 0, 5, 1], true, &mut packed_valid);

    let mut unpacked_valid = occurrence(&[1, 4, 10], "local 2", 0, false);
    push_range(7, &[0, 2, 8], false, &mut unpacked_valid);

    let mut invalid_len = occurrence(&[1, 4, 10], "local 3", 0, true);
    push_range(7, &[0, 1], true, &mut invalid_len);

    let without_enclosing = occurrence(&[1, 4, 10], "local 4", 0, true);

    let doc = document(
        "src/lib.rs",
        1,
        &[packed_valid, unpacked_valid, invalid_len, without_enclosing],
    );
    let raw = minimal_index(&doc);
    let index = decode(&raw).expect("valid scip");
    let occs = &index.documents[0].occurrences;

    assert_eq!(
        occs[0].enclosing_range.as_deref(),
        Some([0, 0, 5, 1].as_slice())
    );
    assert_eq!(
        occs[1].enclosing_range.as_deref(),
        Some([0, 2, 8].as_slice())
    );
    assert_eq!(occs[2].enclosing_range, None);
    assert_eq!(occs[3].enclosing_range, None);
}

#[test]
fn decodes_document_symbols_and_relationships() {
    let impl_rel = relationship_wire(
        "rust-analyzer cargo pkg 1.0 Trait#method().",
        true,
        true,
        false,
    );
    let type_def_rel = relationship_wire("rust-analyzer cargo pkg 1.0 MyType#", false, false, true);
    let sym = symbol_info_wire(
        "rust-analyzer cargo pkg 1.0 Impl#method().",
        &[impl_rel, type_def_rel],
    );

    let mut doc = document("src/lib.rs", 1, &[]);
    bytes_field(3, &sym, &mut doc);

    let raw = minimal_index(&doc);
    let index = decode(&raw).expect("valid scip with symbols");
    assert_eq!(
        index.documents[0].symbols,
        vec![SymbolInformation {
            symbol: "rust-analyzer cargo pkg 1.0 Impl#method().",
            relationships: vec![
                Relationship {
                    symbol: "rust-analyzer cargo pkg 1.0 Trait#method().",
                    is_reference: true,
                    is_implementation: true,
                    is_type_definition: false,
                },
                Relationship {
                    symbol: "rust-analyzer cargo pkg 1.0 MyType#",
                    is_reference: false,
                    is_implementation: false,
                    is_type_definition: true,
                },
            ],
        }]
    );
}

#[test]
fn enforces_total_symbols_limit() {
    let sym = symbol_info_wire("local 1", &[]);
    let mut doc = document("a.rs", 1, &[]);
    bytes_field(3, &sym, &mut doc);
    bytes_field(3, &sym, &mut doc);

    let input = minimal_index(&doc);
    let limited = decode_within(
        &input,
        Limits {
            total_symbols: 1,
            ..LIMITS
        },
    );
    assert!(matches!(limited, Err(ScipError::Limit("total symbols"))));
}

#[test]
fn enforces_total_relationships_limit() {
    let rel1 = relationship_wire("rust-analyzer cargo pkg 1.0 A#", true, false, false);
    let rel2 = relationship_wire("rust-analyzer cargo pkg 1.0 B#", false, true, false);
    let sym = symbol_info_wire("local 1", &[rel1, rel2]);
    let mut doc = document("a.rs", 1, &[]);
    bytes_field(3, &sym, &mut doc);

    let input = minimal_index(&doc);
    assert!(decode_within(&input, LIMITS).is_ok());
    let limited = decode_within(
        &input,
        Limits {
            total_relationships: 1,
            ..LIMITS
        },
    );
    assert!(matches!(
        limited,
        Err(ScipError::Limit("total relationships"))
    ));
}
