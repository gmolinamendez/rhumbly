use super::escaped;

#[test]
fn escapes_invisible_formatting_characters() {
    for character in [
        '\u{00ad}',
        '\u{061c}',
        '\u{180e}',
        '\u{200b}',
        '\u{200f}',
        '\u{2028}',
        '\u{202e}',
        '\u{2060}',
        '\u{206f}',
        '\u{feff}',
        '\u{fff9}',
        '\u{fffb}',
        '\u{e0000}',
        '\u{e0041}',
        '\u{e007f}',
    ] {
        assert_eq!(
            escaped(&format!("a{character}b")),
            format!("a{}b", character.escape_unicode())
        );
    }
    assert_eq!(escaped("β"), "β");
}

#[test]
fn snippets_render_tabs_as_spaces_but_escape_other_controls() {
    assert_eq!(super::escaped_snippet("a\tb\nc\u{1b}"), "a b\\u{a}c\\u{1b}");
}
