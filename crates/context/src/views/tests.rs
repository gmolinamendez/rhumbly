#![allow(clippy::expect_used)]

use super::*;

fn numbered(count: usize) -> String {
    (1..=count).map(|line| format!("line {line}\n")).collect()
}

#[test]
fn small_definitions_are_full_and_large_ones_show_a_signature() {
    let small = "fn small() {\n    1\n}\n";
    let shape = definition(
        small.as_bytes(),
        range(0, small.len()).expect("range"),
        SymbolKind::Function,
        "small",
    )
    .expect("shape");
    assert_eq!(shape.view, View::Full);
    assert_eq!(shape.emit, shape.range);

    let large = format!(
        "pub fn large(a: u8) -> u8 {{\n{}}}\n",
        "    work();\n".repeat(400)
    );
    let shape = definition(
        large.as_bytes(),
        range(0, large.len()).expect("range"),
        SymbolKind::Function,
        "large",
    )
    .expect("shape");
    assert_eq!(shape.view, View::Signature);
    assert_eq!(shape.emit.len(), "pub fn large(a: u8) -> u8 {".len() as u64);
    assert_eq!(shape.range.len(), large.len() as u64);
}

#[test]
fn signature_without_a_brace_is_capped_on_a_line_break() {
    let long = format!("{}\n{}", "a".repeat(300), "b".repeat(300));
    assert_eq!(signature_len(&long), 300);
    assert!(signature_len(&"é".repeat(400)) <= SIGNATURE_MAX);
}

#[test]
fn window_spans_three_lines_each_side_and_clamps_at_file_edges() {
    let source = numbered(20);
    let lines = Lines::new(source.as_bytes());
    let anchor = source.find("line 10").expect("anchor");
    let shape = window(source.as_bytes(), &lines, anchor..anchor + 7, None).expect("shape");
    let shown = &source[shape.range.start() as usize..shape.range.end() as usize];
    assert_eq!(shown.lines().count(), 7);
    assert!(shown.starts_with("line 7") && shown.ends_with("line 13"));

    let head = window(source.as_bytes(), &lines, 0..4, None).expect("shape");
    assert_eq!(head.range.start(), 0);
}

#[test]
fn window_never_exceeds_its_byte_bound_or_splits_a_character() {
    let source = format!("{}\n", "é".repeat(3_000));
    let lines = Lines::new(source.as_bytes());
    let shape = window(source.as_bytes(), &lines, 10..12, None).expect("shape");
    assert!(shape.range.len() as usize <= WINDOW_MAX);
    assert!(text(source.as_bytes(), 0, shape.range.end() as usize).is_some());
}

#[test]
fn small_files_are_whole_and_large_files_show_a_head() {
    let small = numbered(5);
    let shape = file(small.as_bytes(), &Lines::new(small.as_bytes())).expect("shape");
    assert_eq!(
        (shape.view, shape.range.len() as usize),
        (View::Full, small.len())
    );

    let large = numbered(2_000);
    let shape = file(large.as_bytes(), &Lines::new(large.as_bytes())).expect("shape");
    assert_eq!(shape.view, View::FileHead);
    let shown = &large[..shape.range.end() as usize];
    assert_eq!(shown.lines().count(), FILE_HEAD_LINES);
}

#[test]
fn binary_and_empty_files_have_no_shape() {
    assert!(file(b"", &Lines::new(b"")).is_none());
    assert!(file(b"a\0b", &Lines::new(b"a\0b")).is_none());
}

#[test]
fn window_on_a_very_long_line_stays_centered_on_the_match() {
    let source = format!("{}NEEDLE{}\n", "x".repeat(5_000), "y".repeat(5_000));
    let lines = Lines::new(source.as_bytes());
    let anchor = source.find("NEEDLE").expect("needle");
    let shape = window(source.as_bytes(), &lines, anchor..anchor + 6, None).expect("shape");
    let shown = &source[shape.range.start() as usize..shape.range.end() as usize];
    assert!(shown.contains("NEEDLE"));
    assert!(shown.len() <= WINDOW_MAX);
}
