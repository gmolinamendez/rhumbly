use super::{bytes_field, decode, document, minimal_index, occurrence, push_range};

#[test]
fn decodes_typed_scip_ranges_and_prefers_them_to_legacy_ranges() {
    // scip-go emits typed messages with zero-valued coordinates omitted.
    let mut definition = occurrence(&[1, 2, 3], "local 0", 1, true);
    bytes_field(8, &[0x10, 5, 0x18, 9], &mut definition);
    bytes_field(11, &[0x18, 2, 0x20, 1], &mut definition);
    push_range(7, &[1, 0, 10], false, &mut definition);
    let mut reference = occurrence(&[], "local 0", 0, false);
    bytes_field(9, &[0x08, 2, 0x10, 3, 0x18, 3, 0x20, 1], &mut reference);
    bytes_field(10, &[0x08, 2, 0x18, 20], &mut reference);

    let bytes = minimal_index(&document("main.go", 1, &[definition, reference]));
    let index = decode(&bytes).expect("SCIP document");
    let occurrences = &index.documents[0].occurrences;
    assert_eq!(occurrences[0].range.as_deref(), Some(&[0, 5, 9][..]));
    assert_eq!(
        occurrences[0].enclosing_range.as_deref(),
        Some(&[0, 0, 2, 1][..])
    );
    assert_eq!(occurrences[1].range.as_deref(), Some(&[2, 3, 3, 1][..]));
    assert_eq!(
        occurrences[1].enclosing_range.as_deref(),
        Some(&[2, 0, 20][..])
    );
}

#[test]
fn rejects_negative_typed_coordinates_without_falling_back_to_legacy() {
    let mut item = occurrence(&[1, 2, 3], "local 0", 1, true);
    let mut typed = vec![0x08];
    typed.extend([0xff; 9]);
    typed.extend([0x01, 0x18, 3]);
    bytes_field(8, &typed, &mut item);
    let bytes = minimal_index(&document("main.go", 1, &[item]));
    let index = decode(&bytes).expect("SCIP document");
    assert!(index.documents[0].occurrences[0].range.is_none());
}
