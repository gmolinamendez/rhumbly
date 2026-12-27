#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use proptest::{prelude::*, test_runner::RngSeed};
use rhumbly_core::{
    ByteRange, ContentHash, MAX_PATH_MEMBERS, MAX_REPO_ID_BYTES, PathHead, PathMember,
    ReceiverPath, RelativePath, RepoId, split_arity, split_global, valid_type_hint,
    valid_value_type, with_arity, with_global,
};

proptest! {
    #![proptest_config(ProptestConfig {
        rng_seed: RngSeed::Fixed(1),
        ..ProptestConfig::default()
    })]

    #[test]
    fn content_hash_round_trips_through_canonical_hex(bytes in any::<[u8; 32]>()) {
        let hash = ContentHash::new(bytes);
        let encoded = hash.to_string();

        prop_assert_eq!(encoded.len(), 64);
        prop_assert!(encoded.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
        prop_assert_eq!(encoded.parse::<ContentHash>().ok(), Some(hash));
    }

    #[test]
    fn byte_range_accepts_exactly_ordered_offsets(
        (start, end) in prop_oneof![
            (any::<u64>(), any::<u64>()),
            any::<u64>().prop_map(|offset| (offset, offset)),
            Just((0, u64::MAX)),
        ],
    ) {
        let result = ByteRange::new(start, end);

        prop_assert_eq!(result.is_ok(), start <= end);
        if let Ok(range) = result {
            prop_assert_eq!((range.start(), range.end(), range.len()), (start, end, end - start));
        }
    }

    #[test]
    fn relative_path_rejects_parent_components_at_any_depth(
        parents in proptest::collection::vec("[a-z0-9_]{1,12}", 0..5),
        children in proptest::collection::vec("[a-z0-9_]{1,12}", 0..5),
    ) {
        let path = parents
            .iter()
            .map(String::as_str)
            .chain([".."])
            .chain(children.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join("/");

        prop_assert!(RelativePath::new(path).is_err());
    }

    #[test]
    fn receiver_path_round_trips(
        head in "[a-zA-Z0-9_é界]{1,128}",
        head_kind in 0..=2,
        head_arity in proptest::option::of(0u8..=63),
        members in proptest::collection::vec(("[a-zA-Z0-9_é界]{1,128}", any::<bool>(), any::<bool>()), 0..=MAX_PATH_MEMBERS),
    ) {
        let path = ReceiverPath {
            head: match head_kind {
                0 => PathHead::Type(&head),
                1 => PathHead::Static(&head),
                _ => PathHead::Scoped(&head),
            },
            head_arity,
            members: members.iter().map(|(name, call, awaited)| PathMember { name, call: *call, awaited: *awaited }).collect(),
        };
        let encoded = ReceiverPath::encode(path.head, path.head_arity, &path.members).expect("valid path");
        prop_assert_eq!(ReceiverPath::parse(&encoded), Some(path));
    }

    #[test]
    fn receiver_path_parse_handles_arbitrary_strings(text in any::<String>()) {
        if let Some(path) = ReceiverPath::parse(&text) {
            let encoded = ReceiverPath::encode(path.head, path.head_arity, &path.members);
            prop_assert_eq!(encoded.as_deref(), Some(text.as_str()));
        }
    }

    #[test]
    fn type_hint_split_and_join_agree_on_arbitrary_strings(text in any::<String>()) {
        let (base, arity) = split_arity(&text);
        prop_assert!(!base.contains('`'));
        if valid_type_hint(&text) {
            prop_assert_eq!(with_arity(base, arity), text);
        }
    }
}

#[test]
fn scoped_receiver_path_round_trips_with_member_kinds_intact() {
    let text = "@scoped:Policy.Make().Worker";
    let path = ReceiverPath::parse(text).expect("valid scoped receiver path");
    assert_eq!(path.head, PathHead::Scoped("Policy"));
    assert_eq!(
        path.members,
        [
            PathMember {
                name: "Make",
                call: true,
                awaited: false,
            },
            PathMember {
                name: "Worker",
                call: false,
                awaited: false,
            },
        ],
    );
    assert_eq!(
        ReceiverPath::encode(path.head, path.head_arity, &path.members).as_deref(),
        Some(text)
    );
}

#[test]
fn receiver_path_head_carries_arity_and_members_reject_it() {
    for (text, head, arity) in [
        ("Policy`1.Make()", PathHead::Type("Policy"), Some(1)),
        ("@type:Policy`0", PathHead::Static("Policy"), Some(0)),
        (
            "@scoped:Policy`63.Worker",
            PathHead::Scoped("Policy"),
            Some(63),
        ),
        ("Policy", PathHead::Type("Policy"), None),
        ("@isa:Foo", PathHead::Instance("Foo"), None),
        ("@isa:\\Foo", PathHead::Instance("\\Foo"), None),
    ] {
        let path = ReceiverPath::parse(text).expect("valid path");
        assert_eq!((path.head, path.head_arity), (head, arity), "{text}");
        assert_eq!(
            ReceiverPath::encode(path.head, path.head_arity, &path.members).as_deref(),
            Some(text)
        );
    }
    for text in [
        "Policy.Make`1()",
        "Policy.Make`1",
        "Policy`64",
        "Policy`01",
        "Policy`",
        "`1",
        "Policy`1`1",
        "@type:Policy`x",
    ] {
        assert_eq!(ReceiverPath::parse(text), None, "{text}");
    }
}

#[test]
fn type_hint_grammar_strips_malformed_suffixes() {
    for (text, base, arity) in [
        ("Foo`2", "Foo", Some(2)),
        ("Foo`0", "Foo", Some(0)),
        ("Foo`63", "Foo", Some(63)),
        ("Foo", "Foo", None),
        ("*", "*", None),
        ("Foo`64", "Foo", None),
        ("Foo`01", "Foo", None),
        ("Foo`", "Foo", None),
        ("Foo`-1", "Foo", None),
        ("A`1`2", "A", None),
        ("`", "", None),
        ("`1", "", None),
    ] {
        assert_eq!(split_arity(text), (base, arity), "{text}");
        assert_eq!(
            valid_type_hint(text),
            !base.is_empty() && (arity.is_some() || base == text)
        );
    }
    assert!(valid_value_type("Foo`1"));
    assert!(valid_value_type("Foo"));
    for text in [
        "Task`0", "Task`1", "void`0", "Foo`64", "Foo`", "`1", "Foo`1`1", "Foo<T>`1",
    ] {
        assert!(!valid_value_type(text), "{text}");
    }
    assert_eq!(with_arity("Foo", Some(3)), "Foo`3");
    assert_eq!(with_arity("Foo", None), "Foo");
    assert_eq!(with_arity("Foo", Some(64)), "Foo");
}

#[test]
fn global_marker_grammar_strips_malformed_markers() {
    for (text, name, global) in [
        ("\\Foo", "Foo", true),
        ("Foo", "Foo", false),
        ("\\A\\B", "B", false),
        ("A\\B", "B", false),
        ("\\", "", false),
        ("\\\\Foo", "Foo", false),
    ] {
        assert_eq!(split_global(text), (name, global), "{text}");
        assert_eq!(
            valid_type_hint(text),
            !name.is_empty() && (global || name == text)
        );
    }
    assert!(valid_value_type("\\DateTime"));
    for text in ["\\", "\\A\\B", "\\self", "\\Task`0", "\\Foo<T>"] {
        assert!(!valid_value_type(text), "{text}");
    }
    assert_eq!(with_global("Foo", true), "\\Foo");
    assert_eq!(with_global("Foo", false), "Foo");
    let encoded = ReceiverPath::encode(PathHead::Type("\\Foo"), None, &[]).expect("encodes");
    let path = ReceiverPath::parse(&encoded).expect("parses");
    assert_eq!(path.head, PathHead::Type("\\Foo"));
    assert!(ReceiverPath::parse("\\A\\B.m").is_none());
}

#[test]
fn repo_id_validates_format_and_rejects_traversal() {
    for valid in [
        "a",
        "rhumbly-core",
        "service_1.v2",
        &"x".repeat(MAX_REPO_ID_BYTES),
    ] {
        let id = RepoId::new(valid).expect("valid repo id");
        assert_eq!(id.as_str(), valid);
    }
    for invalid in [
        "",
        ".",
        "..",
        "a..b",
        "a/b",
        "a\\b",
        "a b",
        "a\0b",
        "repo:1",
        &"x".repeat(MAX_REPO_ID_BYTES + 1),
    ] {
        assert!(RepoId::new(invalid).is_err(), "{invalid:?}");
    }
}

#[test]
fn the_unknown_path_head_takes_no_members_or_arity() {
    let encoded = ReceiverPath::encode(PathHead::Unknown, None, &[]).expect("encodes");
    let path = ReceiverPath::parse(&encoded).expect("decodes");
    assert_eq!((path.head, path.members.len()), (PathHead::Unknown, 0));

    let member = PathMember {
        name: "make",
        call: true,
        awaited: false,
    };
    assert_eq!(
        ReceiverPath::encode(PathHead::Unknown, None, &[member]),
        None
    );
    assert_eq!(ReceiverPath::encode(PathHead::Unknown, Some(1), &[]), None);
    for text in ["@unknown.make()", "@unknown`1", "@unknownType"] {
        assert_eq!(ReceiverPath::parse(text), None, "{text}");
    }
}

#[test]
fn class_names_are_plain_segments_without_a_leading_separator() {
    for name in ["Post", r"App\Models\Post"] {
        assert!(rhumbly_core::valid_class_name(name), "{name}");
    }
    let long = "a".repeat(1025);
    for name in [
        "",
        r"\Post",
        r"App\\Post",
        r"App\",
        "App.Post",
        "Post\n",
        "@class",
        &long,
    ] {
        assert!(!rhumbly_core::valid_class_name(name), "{name}");
    }
}
