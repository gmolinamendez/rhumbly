use super::*;

#[test]
fn php_keeps_the_global_marker_in_every_hint_column_and_other_languages_strip_it()
-> Result<(), StoreError> {
    let (extension, bases, value, receiver) = sanitized(Language::Php, "\\DateTime")?;
    assert_eq!(extension.as_deref(), Some("\\DateTime"));
    assert_eq!(bases, ["\\DateTime"]);
    assert_eq!(value.as_deref(), Some("\\DateTime"));
    assert_eq!(receiver.as_deref(), Some("\\DateTime"));
    // A backslash is not a marker in C# or Rust: the hint is dropped, not stripped to a name.
    for language in [Language::CSharp, Language::Rust] {
        for written in ["\\DateTime", "A\\B"] {
            let (extension, bases, value, receiver) = sanitized(language, written)?;
            assert_eq!(
                (extension, bases, value, receiver),
                (None, vec![], None, None),
                "{language:?} {written}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_malformed_global_marker_is_stripped_to_a_short_name_hint() -> Result<(), StoreError> {
    for (written, kept) in [("\\A\\B", "B"), ("A\\B", "B"), ("\\\\B", "B")] {
        let (extension, bases, value, receiver) = sanitized(Language::Php, written)?;
        assert_eq!(extension.as_deref(), Some(kept), "{written}");
        assert_eq!(bases, [kept], "{written}");
        assert_eq!(value.as_deref(), Some(kept), "{written}");
        assert_eq!(receiver.as_deref(), Some(kept), "{written}");
    }
    // A bare marker leaves no name, so the hint is dropped like any malformed name.
    let (extension, bases, value, receiver) = sanitized(Language::Php, "\\")?;
    assert_eq!(
        (extension, bases, value, receiver),
        (None, vec![], None, None)
    );
    Ok(())
}

#[test]
fn path_heads_keep_the_global_marker_for_php_only() -> Result<(), StoreError> {
    for (language, written, kept) in [
        (Language::Php, "\\Foo.item", "\\Foo.item"),
        (Language::Php, "@type:\\Foo.make()", "@type:\\Foo.make()"),
        (Language::Php, "@isa:\\Foo", "@isa:\\Foo"),
        (Language::Php, "\\A\\B.item", "B.item"),
    ] {
        let mut extraction = definition(ByteRange::new(3, 9)?, None)?;
        extraction.references = vec![call(None, Some(written))];
        let result = cached(language, extraction);
        assert_eq!(
            result.references()[0].receiver_path.as_deref(),
            Some(kept),
            "{language:?} {written}"
        );
    }
    Ok(())
}

#[test]
fn a_backslash_in_a_csharp_or_rust_path_head_drops_the_path() -> Result<(), StoreError> {
    for (language, written) in [
        (Language::CSharp, "\\Foo.item"),
        (Language::Rust, "@type:\\Foo.item"),
        (Language::CSharp, "@isa:\\Foo"),
    ] {
        let mut extraction = definition(ByteRange::new(3, 9)?, None)?;
        extraction.references = vec![call(None, Some(written))];
        let result = cached(language, extraction);
        assert_eq!(result.references().len(), 1, "{written}");
        assert_eq!(result.references()[0].receiver_path, None, "{written}");
    }
    Ok(())
}
