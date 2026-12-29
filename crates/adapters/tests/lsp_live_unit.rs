#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use proptest::{prelude::*, test_runner::RngSeed};
#[cfg(unix)]
use rhumbly_adapters::lsp_live::uri::read_workspace_file;
use rhumbly_adapters::lsp_live::{
    LspLimits, LspLiveError, LspPosition, LspRange, ServerTrust, byte_offset_to_utf16_position,
    lsp_range_to_byte_range,
    transport::read_frame,
    trust::build_command,
    uri::{path_to_file_uri, uri_to_relative_path},
    utf16_position_to_byte_offset,
};
use rhumbly_core::{ByteRange, RelativePath};
use std::io::BufReader;
use tempfile::TempDir;

#[test]
fn untrusted_server_is_always_refused() {
    let dir = TempDir::new().expect("tempdir");
    let err = build_command(&ServerTrust::Untrusted, dir.path()).expect_err("untrusted");
    assert!(matches!(err, LspLiveError::UntrustedServer));
}

#[test]
fn trust_gate_rejects_shells_empty_and_nul_bytes() {
    let dir = TempDir::new().expect("tempdir");
    for bad_cmd in [
        "",
        "   ",
        "sh",
        "/bin/sh",
        "bash",
        "bash.exe",
        "sh.EXE",
        "csh",
        "/usr/bin/tcsh",
        "ash",
        "nu",
        "nu.exe",
        "cmd.exe",
        "powershell.EXE",
        "pwsh",
        "pwsh.exe",
        "a\0b",
    ] {
        let trust = ServerTrust::ExplicitlyApproved {
            command: bad_cmd.to_owned(),
            args: Vec::new(),
            allowlisted_env: Vec::new(),
        };
        let err = build_command(&trust, dir.path()).expect_err("bad command");
        assert!(matches!(err, LspLiveError::InvalidExecutable(_)));
    }

    let bad_arg = ServerTrust::ExplicitlyApproved {
        command: "rust-analyzer".to_owned(),
        args: vec!["--bad\0arg".to_owned()],
        allowlisted_env: Vec::new(),
    };
    assert!(matches!(
        build_command(&bad_arg, dir.path()),
        Err(LspLiveError::InvalidArg)
    ));

    for bad_env_name in [
        "BAD=NAME",
        "LD_PRELOAD",
        "LD_LIBRARY_PATH",
        "LD_AUDIT",
        "LD_DEBUG",
        "DYLD_INSERT_LIBRARIES",
        "DYLD_LIBRARY_PATH",
        "DYLD_FRAMEWORK_PATH",
        "ld_preload",
        "dyld_fallback_library_path",
        "NODE_OPTIONS",
        "node_options",
        "PYTHONSTARTUP",
        "PYTHONPATH",
        "PERL5OPT",
        "RUBYOPT",
        "BASH_ENV",
        "ENV",
        "RUSTC_WRAPPER",
        "rustc_wrapper",
    ] {
        let bad_env = ServerTrust::ExplicitlyApproved {
            command: "rust-analyzer".to_owned(),
            args: Vec::new(),
            allowlisted_env: vec![bad_env_name.to_owned()],
        };
        assert!(
            matches!(
                build_command(&bad_env, dir.path()),
                Err(LspLiveError::InvalidEnv)
            ),
            "expected {bad_env_name} to be rejected"
        );
    }

    let ok_env = ServerTrust::ExplicitlyApproved {
        command: std::env::current_exe()
            .expect("exe")
            .to_string_lossy()
            .into_owned(),
        args: Vec::new(),
        allowlisted_env: vec![
            "PATH".to_owned(),
            "VIRTUAL_ENV".to_owned(),
            "NODE_PATH".to_owned(),
        ],
    };
    let canon = dir.path().canonicalize().expect("canon");
    assert!(build_command(&ok_env, &canon).is_ok());
}

#[test]
fn encoding_handles_crlf_utf8_and_surrogate_pairs() {
    let src = "a\r\n😀b\ncafé";
    // Line 0: "a" (offset 0..1), "\r\n" (1..3)
    assert_eq!(
        byte_offset_to_utf16_position(src, 0),
        Some(LspPosition {
            line: 0,
            character: 0
        })
    );
    assert_eq!(
        byte_offset_to_utf16_position(src, 1),
        Some(LspPosition {
            line: 0,
            character: 1
        })
    );
    // Splitting "\r\n" at byte 2 is invalid.
    assert_eq!(byte_offset_to_utf16_position(src, 2), None);

    // Line 1: "😀b" starts at byte 3; '😀' is 4 UTF-8 bytes and 2 UTF-16 units.
    assert_eq!(
        byte_offset_to_utf16_position(src, 3),
        Some(LspPosition {
            line: 1,
            character: 0
        })
    );
    // Inside UTF-8 encoding of '😀'
    assert_eq!(byte_offset_to_utf16_position(src, 4), None);
    // Splitting UTF-16 surrogate pair of '😀' at character=1 is invalid.
    assert_eq!(
        utf16_position_to_byte_offset(
            src,
            LspPosition {
                line: 1,
                character: 1
            }
        ),
        None
    );
    assert_eq!(
        byte_offset_to_utf16_position(src, 7),
        Some(LspPosition {
            line: 1,
            character: 2
        })
    );
    assert_eq!(
        utf16_position_to_byte_offset(
            src,
            LspPosition {
                line: 1,
                character: 2
            }
        ),
        Some(7)
    );

    let range = LspRange {
        start: LspPosition {
            line: 1,
            character: 0,
        },
        end: LspPosition {
            line: 1,
            character: 3,
        },
    };
    assert_eq!(
        lsp_range_to_byte_range(src, range),
        Some(ByteRange::new(3, 8).expect("range"))
    );
    // Inverted range rejected.
    assert_eq!(
        lsp_range_to_byte_range(
            src,
            LspRange {
                start: range.end,
                end: range.start
            }
        ),
        None
    );
}

#[test]
fn uri_enforces_workspace_containment_and_rejects_traversal_and_symlinks() {
    let outer = TempDir::new().expect("outer");
    let root = outer.path().join("repo");
    let outside = outer.path().join("outside.rs");
    std::fs::create_dir_all(root.join("src")).expect("mkdir");
    std::fs::write(root.join("src/lib.rs"), "pub fn ok() {}\n").expect("write lib");
    std::fs::write(&outside, "pub fn secret() {}\n").expect("write outside");

    let canon_root = std::fs::canonicalize(&root).expect("canon");
    let valid_uri = path_to_file_uri(
        &canon_root,
        Some(&RelativePath::new("src/lib.rs").expect("rel")),
    )
    .expect("uri");
    assert_eq!(
        uri_to_relative_path(&root, &valid_uri).expect("valid"),
        RelativePath::new("src/lib.rs").expect("rel")
    );

    let root_uri = path_to_file_uri(&canon_root, None).expect("root uri");
    let escaped_dotdot = format!("{root_uri}/src/../../outside.rs");
    assert!(matches!(
        uri_to_relative_path(&root, &escaped_dotdot),
        Err(LspLiveError::OutsideWorkspace(_))
    ));

    let escaped_pct = format!("{root_uri}/src/%2e%2e/outside.rs");
    assert!(uri_to_relative_path(&root, &escaped_pct).is_err());

    let remote_host = format!(
        "{}/src/lib.rs",
        root_uri.replacen("file://", "file://evil.example", 1)
    );
    assert!(matches!(
        uri_to_relative_path(&root, &remote_host),
        Err(LspLiveError::InvalidUri(_))
    ));

    #[cfg(unix)]
    {
        let link_file = root.join("src/link.rs");
        std::os::unix::fs::symlink(&outside, &link_file).expect("symlink file");
        let link_uri = format!("file://{}/src/link.rs", canon_root.display());
        assert!(matches!(
            uri_to_relative_path(&root, &link_uri),
            Err(LspLiveError::OutsideWorkspace(_))
        ));

        let link_dir = root.join("linked_dir");
        std::os::unix::fs::symlink(outer.path(), &link_dir).expect("symlink dir");
        let link_dir_uri = format!("file://{}/linked_dir/outside.rs", canon_root.display());
        assert!(matches!(
            uri_to_relative_path(&root, &link_dir_uri),
            Err(LspLiveError::OutsideWorkspace(_))
        ));

        let fifo_path = root.join("src/pipe.rs");
        let fifo_ok = std::process::Command::new("mkfifo")
            .arg(&fifo_path)
            .status()
            .expect("mkfifo")
            .success();
        assert!(fifo_ok);
        let pipe_rel = RelativePath::new("src/pipe.rs").expect("rel");
        assert!(matches!(
            read_workspace_file(&canon_root, &pipe_rel, 1024),
            Err(LspLiveError::OutsideWorkspace(_))
        ));
    }
}

#[test]
fn transport_rejects_oversized_content_length_and_header_bombs() {
    let limits = LspLimits {
        max_message_bytes: 1024,
        max_header_bytes: 64,
        max_header_lines: 3,
        ..LspLimits::default()
    };

    // Huge Content-Length must fail before allocation (no OOM on 1 TiB declaration).
    let giant = b"Content-Length: 1099511627776\r\n\r\n{}";
    let mut reader = BufReader::new(&giant[..]);
    let err = read_frame(&mut reader, &limits).expect_err("giant content-length");
    assert!(matches!(
        err,
        LspLiveError::MessageTooLarge {
            size: 1_099_511_627_776,
            max: 1024
        }
    ));

    let dup = b"Content-Length: 2\r\nContent-Length: 2\r\n\r\n{}";
    let mut dup_reader = BufReader::new(&dup[..]);
    assert!(matches!(
        read_frame(&mut dup_reader, &limits),
        Err(LspLiveError::Protocol(_))
    ));

    let many_lines = b"X-A: 1\r\nX-B: 2\r\nX-C: 3\r\nContent-Length: 2\r\n\r\n{}";
    let mut line_reader = BufReader::new(&many_lines[..]);
    assert!(matches!(
        read_frame(&mut line_reader, &limits),
        Err(LspLiveError::TooManyHeaderLines)
    ));

    let long_header = format!("X-Pad: {}\r\nContent-Length: 2\r\n\r\n{{}}", "a".repeat(80));
    let mut byte_reader = BufReader::new(long_header.as_bytes());
    assert!(matches!(
        read_frame(&mut byte_reader, &limits),
        Err(LspLiveError::HeaderTooLarge)
    ));

    for bad_len in [
        b"Content-Length: +2\r\n\r\n{}".as_slice(),
        b"Content-Length: -2\r\n\r\n{}",
        b"Content-Length: \r\n\r\n{}",
        b"Content-Length: 2x\r\n\r\n{}",
    ] {
        let mut bad_reader = BufReader::new(bad_len);
        assert!(matches!(
            read_frame(&mut bad_reader, &limits),
            Err(LspLiveError::Protocol(_))
        ));
    }
}

fn unicode_strategy() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop_oneof![
            Just("\n".to_owned()),
            Just("\r\n".to_owned()),
            Just("\r".to_owned()),
            Just("a".to_owned()),
            Just("é".to_owned()),
            Just("中".to_owned()),
            Just("😀".to_owned()),
            Just("🦀".to_owned()),
            any::<char>().prop_map(|c| c.to_string()),
        ],
        0..48,
    )
    .prop_map(|parts| parts.concat())
}
/// The LSP specification: a character past the line length defaults back to the line length.
#[test]
fn a_character_past_the_line_end_is_the_line_end() {
    let source = "ab\r\n😀b\nlast";
    for (line, line_end) in [(0, 2), (1, 9), (2, 14)] {
        for character in [50, u32::MAX] {
            assert_eq!(
                utf16_position_to_byte_offset(source, LspPosition { line, character }),
                Some(line_end),
                "{line}:{character}"
            );
        }
    }
    let past_the_file = LspPosition {
        line: 3,
        character: 0,
    };
    assert_eq!(utf16_position_to_byte_offset(source, past_the_file), None);
}

proptest! {
    #![proptest_config(ProptestConfig {
        rng_seed: RngSeed::Fixed(0x5EED_15B0),
        ..ProptestConfig::default()
    })]

    #[test]
    fn utf16_round_trips_from_arbitrary_byte_offsets(
        source in unicode_strategy(),
        raw_offset in 0_usize..256,
    ) {
        let offset = raw_offset.min(source.len().saturating_add(4));
        if let Some(pos) = byte_offset_to_utf16_position(&source, offset) {
            prop_assert_eq!(utf16_position_to_byte_offset(&source, pos), Some(offset));
        }
    }

    #[test]
    fn utf16_round_trips_from_arbitrary_positions(
        source in unicode_strategy(),
        line in 0_u32..32,
        character in 0_u32..32,
    ) {
        let pos = LspPosition { line, character };
        if let Some(offset) = utf16_position_to_byte_offset(&source, pos) {
            prop_assert!(source.is_char_boundary(offset));
            let found = byte_offset_to_utf16_position(&source, offset).expect("line and column");
            let at_line_end = source[offset..].chars().next().is_none_or(|next| "\r\n".contains(next));
            prop_assert_eq!(found.line, line);
            prop_assert!(found.character == character || found.character < character && at_line_end);
        }
    }
}
