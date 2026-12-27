#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_core::{Certainty, ContentHash, ExtractionStatus, RelativePath};
use rhumbly_index::{
    IndexError, PublishedState, WalkLimits, import_scip, index, read_published_calls,
};
use rhumbly_store::SemanticEdgeKind;
use std::fs;
use tempfile::tempdir;

fn bytes_field(tag: u8, value: &[u8], out: &mut Vec<u8>) {
    out.push((tag << 3) | 2);
    write_varint(value.len() as u64, out);
    out.extend_from_slice(value);
}

fn int_field(tag: u8, value: u64, out: &mut Vec<u8>) {
    out.push(tag << 3);
    write_varint(value, out);
}

fn write_varint(mut value: u64, out: &mut Vec<u8>) {
    while value >= 128 {
        out.push(u8::try_from(value & 127).expect("7 bits") | 128);
        value >>= 7;
    }
    out.push(u8::try_from(value).expect("7 bits"));
}

fn occ(range: &[u32], enclosing: Option<&[u32]>, symbol: &str, roles: u64) -> Vec<u8> {
    let mut out = Vec::new();
    for &v in range {
        int_field(1, u64::from(v), &mut out);
    }
    bytes_field(2, symbol.as_bytes(), &mut out);
    if roles != 0 {
        int_field(3, roles, &mut out);
    }
    if let Some(enc) = enclosing {
        for &v in enc {
            int_field(7, u64::from(v), &mut out);
        }
    }
    out
}

fn sym_info(symbol: &str, rels: &[(&str, bool, bool)]) -> Vec<u8> {
    let mut out = Vec::new();
    bytes_field(1, symbol.as_bytes(), &mut out);
    for &(target, is_impl, is_type_def) in rels {
        let mut rel = Vec::new();
        bytes_field(1, target.as_bytes(), &mut rel);
        if is_impl {
            int_field(3, 1, &mut rel);
        }
        if is_type_def {
            int_field(4, 1, &mut rel);
        }
        bytes_field(4, &rel, &mut out);
    }
    out
}

fn scip_index(tool_name: &str, tool_version: &str, docs: &[Vec<u8>]) -> Vec<u8> {
    let mut tool = Vec::new();
    bytes_field(1, tool_name.as_bytes(), &mut tool);
    bytes_field(2, tool_version.as_bytes(), &mut tool);
    let mut meta = Vec::new();
    bytes_field(2, &tool, &mut meta);
    int_field(4, 1, &mut meta);

    let mut out = Vec::new();
    bytes_field(1, &meta, &mut out);
    for doc in docs {
        bytes_field(2, doc, &mut out);
    }
    out
}

fn document(path: &str, occs: &[Vec<u8>], syms: &[Vec<u8>]) -> Vec<u8> {
    let mut doc = Vec::new();
    bytes_field(1, path.as_bytes(), &mut doc);
    for o in occs {
        bytes_field(2, o, &mut doc);
    }
    for s in syms {
        bytes_field(3, s, &mut doc);
    }
    bytes_field(4, b"rust", &mut doc);
    int_field(6, 1, &mut doc);
    doc
}

fn unwrap_available<T>(state: PublishedState<T>) -> T {
    match state {
        PublishedState::Available { snapshot, .. } => Some(snapshot),
        _ => None,
    }
    .expect("expected published snapshot")
}

#[cfg(unix)]
#[test]
fn rejects_symlinked_scip_file() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("lib.rs"), "pub fn a() {}\n").expect("write source");
    index(dir.path(), &WalkLimits::default()).expect("index");

    let real = dir.path().join("real.scip");
    let link = dir.path().join("link.scip");
    fs::write(&real, scip_index("rust-analyzer", "1.0", &[])).expect("write scip");
    std::os::unix::fs::symlink(&real, &link).expect("create symlink");

    let err = import_scip(dir.path(), &link).expect_err("symlink must be rejected");
    assert!(matches!(err, IndexError::UnexpectedType { .. }));
}

#[test]
fn imports_scip_and_replaces_prior_import_for_same_extractor() {
    let dir = tempdir().expect("tempdir");
    let src = "fn target() {}\nfn caller() { target(); }\nstruct MyImpl;\n";
    let src_path = dir.path().join("lib.rs");
    fs::write(&src_path, src).expect("write source");
    index(dir.path(), &WalkLimits::default()).expect("index");

    let target_sym = "rust-analyzer cargo pkg 1.0 target().";
    let caller_sym = "rust-analyzer cargo pkg 1.0 caller().";
    let impl_sym = "rust-analyzer cargo pkg 1.0 MyImpl#";
    let trait_sym = "rust-analyzer cargo ext 1.0 Trait#";
    let ext_sym = "rust-analyzer cargo std 1.0 println!().";

    let doc1 = document(
        "lib.rs",
        &[
            occ(&[0, 3, 9], Some(&[0, 0, 14]), target_sym, 1),
            occ(&[1, 3, 9], Some(&[1, 0, 25]), caller_sym, 1),
            occ(&[1, 14, 20], None, target_sym, 0),
            occ(&[1, 14, 20], None, ext_sym, 0),
            occ(&[2, 7, 13], Some(&[2, 0, 14]), impl_sym, 1),
        ],
        &[sym_info(
            impl_sym,
            &[(trait_sym, true, false), (target_sym, false, true)],
        )],
    );
    let scip_path = dir.path().join("index.scip");
    fs::write(&scip_path, scip_index("Rust-Analyzer", "1.100.0", &[doc1])).expect("write scip");

    let report = import_scip(dir.path(), &scip_path).expect("import scip");
    assert_eq!(report.extractor, "rhumbly.scip.rust-analyzer/1");
    assert_eq!(report.tool_name.as_deref(), Some("Rust-Analyzer"));
    assert_eq!(report.tool_version.as_deref(), Some("1.100.0"));
    assert_eq!(report.documents_processed, 1);
    assert_eq!(report.symbols_imported, 3);
    assert_eq!(report.edges_imported, 4);
    assert_eq!(report.skipped_documents, 0);
    assert_eq!(report.skipped_occurrences, 0);

    let file_hash = *blake3::hash(src.as_bytes()).as_bytes();
    let state = read_published_calls(
        dir.path(),
        std::time::Duration::from_secs(5),
        |_, snapshot| {
            let summaries = snapshot.semantic_index_summaries()?;
            let to_target = snapshot.semantic_edges_to_target(file_hash, 0, 14, 10)?;
            let from_caller = snapshot.semantic_edges_from_source(file_hash, 15, 42, 10)?;
            let from_impl = snapshot.semantic_edges_from_source(file_hash, 43, 60, 10)?;
            Ok((summaries, to_target, from_caller, from_impl))
        },
    )
    .expect("read store");
    let (summaries, to_target, from_caller, from_impl) = unwrap_available(state);
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].status, ExtractionStatus::Ok);
    assert_eq!(to_target.len(), 2);
    assert_eq!(from_caller.len(), 2);
    assert!(from_caller[0].source_symbol_id.is_some());
    assert_eq!(from_caller[0].certainty, Certainty::VerifiedStatic);
    assert_eq!(from_impl.len(), 2);
    let impl_edge = from_impl
        .iter()
        .find(|e| e.kind == SemanticEdgeKind::Implementation)
        .expect("impl edge");
    assert_eq!(impl_edge.certainty, Certainty::Candidate);
    let type_edge = from_impl
        .iter()
        .find(|e| e.kind == SemanticEdgeKind::TypeDefinition)
        .expect("type def edge");
    assert_eq!(type_edge.certainty, Certainty::VerifiedStatic);

    // Re-import with same extractor replaces cleanly instead of duplicating.
    let doc2 = document(
        "lib.rs",
        &[
            occ(&[0, 3, 9], Some(&[0, 0, 14]), target_sym, 1),
            occ(&[1, 3, 9], Some(&[1, 0, 25]), caller_sym, 1),
            occ(&[1, 14, 20], None, target_sym, 0),
        ],
        &[],
    );
    fs::write(&scip_path, scip_index("rust-analyzer", "1.101.0", &[doc2])).expect("write scip 2");
    let report2 = import_scip(dir.path(), &scip_path).expect("re-import scip");
    assert_eq!(report2.edges_imported, 1);

    let state2 = read_published_calls(
        dir.path(),
        std::time::Duration::from_secs(5),
        |_, snapshot| snapshot.semantic_index_summaries(),
    )
    .expect("read store 2");
    let summaries2 = unwrap_available(state2);
    assert_eq!(summaries2.len(), 1);
    assert_eq!(summaries2[0].edge_count, 1);
    assert_eq!(summaries2[0].tool_version.as_deref(), Some("1.101.0"));
    let _ = (ContentHash::new(file_hash), RelativePath::new("lib.rs"));
}

#[test]
fn skips_invalid_paths_and_invalid_occurrences() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("lib.rs"), "fn ok() {}\n").expect("write source");
    index(dir.path(), &WalkLimits::default()).expect("index");

    let bad_doc = document("../outside.rs", &[occ(&[0, 0, 1], None, "local 1", 1)], &[]);
    let ok_doc = document(
        "lib.rs",
        &[
            occ(&[0, 3, 5], None, "rust-analyzer cargo p 1.0 ok().", 1),
            occ(&[99, 0, 5], None, "rust-analyzer cargo p 1.0 bad().", 0),
        ],
        &[],
    );
    let scip_path = dir.path().join("partial.scip");
    fs::write(
        &scip_path,
        scip_index("custom@tool", "0.1", &[bad_doc, ok_doc]),
    )
    .expect("write scip");

    let report = import_scip(dir.path(), &scip_path).expect("import scip");
    assert_eq!(report.extractor, "rhumbly.scip.customtool/1");
    assert_eq!(report.documents_processed, 1);
    assert_eq!(report.skipped_documents, 1);
    assert_eq!(report.skipped_occurrences, 1);
    assert_eq!(report.symbols_imported, 1);
    assert_eq!(report.edges_imported, 0);
}

#[test]
fn skips_secret_unindexed_and_duplicate_documents_and_strips_metadata_controls() {
    let dir = tempdir().expect("tempdir");
    let lib_src = "fn target() {}\nfn caller() { target(); }\n";
    fs::write(dir.path().join("lib.rs"), lib_src).expect("write source");
    fs::write(dir.path().join(".env"), "SECRET=supersecret\n").expect("write .env");

    // Unindexed workspace must fail cleanly before importing.
    let scip_path = dir.path().join("index.scip");
    fs::write(&scip_path, scip_index("rust-analyzer", "1.0", &[])).expect("write empty scip");
    assert!(matches!(
        import_scip(dir.path(), &scip_path),
        Err(IndexError::NotIndexed)
    ));

    // Index workspace (excludes .env), then create an unindexed file on disk afterward.
    index(dir.path(), &WalkLimits::default()).expect("index");
    fs::write(
        dir.path().join("unindexed.rs"),
        "fn secret_unindexed() {}\n",
    )
    .expect("write unindexed");

    let target_sym = "rust-analyzer cargo pkg 1.0 target().";
    let caller_sym = "rust-analyzer cargo pkg 1.0 caller().";

    let env_doc = document(".env", &[occ(&[0, 0, 6], None, "local secret", 1)], &[]);
    let unindexed_doc = document(
        "unindexed.rs",
        &[occ(&[0, 3, 19], None, "local unindexed", 1)],
        &[],
    );
    let ok_doc = document(
        "lib.rs",
        &[
            occ(&[0, 3, 9], Some(&[0, 0, 14]), target_sym, 1),
            occ(&[1, 3, 9], Some(&[1, 0, 25]), caller_sym, 1),
            occ(&[1, 14, 20], None, target_sym, 0),
        ],
        &[],
    );
    let dup_doc = document(
        "lib.rs",
        &[
            occ(&[0, 3, 9], Some(&[0, 0, 14]), target_sym, 1),
            occ(&[1, 14, 20], None, target_sym, 0),
        ],
        &[],
    );

    // Control + BiDi/invisible formatting chars in tool_name/tool_version are stripped.
    fs::write(
        &scip_path,
        scip_index(
            "rust\x1b[31m-analyzer\u{202e}",
            "\u{0007}\u{200b}\u{feff}",
            &[env_doc, unindexed_doc, ok_doc, dup_doc],
        ),
    )
    .expect("write scip");

    let report = import_scip(dir.path(), &scip_path).expect("import scip");
    assert_eq!(report.tool_name.as_deref(), Some("rust[31m-analyzer"));
    assert_eq!(report.tool_version, None);
    assert_eq!(report.documents_processed, 1);
    assert_eq!(report.skipped_documents, 3);
    assert_eq!(report.symbols_imported, 2);
    assert_eq!(report.edges_imported, 1);
}

#[test]
fn distinguishes_call_occurrences_from_non_call_references() {
    let dir = tempdir().expect("tempdir");
    let src = "fn target() {}\nfn caller() { let f = target; target(); }\n";
    fs::write(dir.path().join("lib.rs"), src).expect("write source");
    index(dir.path(), &WalkLimits::default()).expect("index");

    let target_sym = "rust-analyzer cargo pkg 1.0 target().";
    let caller_sym = "rust-analyzer cargo pkg 1.0 caller().";
    let line1 = src.lines().nth(1).expect("line 1");
    let ref_col = u32::try_from(line1.find("target;").expect("ref")).expect("u32");
    let call_col = u32::try_from(line1.find("target()").expect("call")).expect("u32");

    let doc = document(
        "lib.rs",
        &[
            occ(&[0, 3, 9], Some(&[0, 0, 14]), target_sym, 1),
            occ(&[1, 3, 9], Some(&[1, 0, 40]), caller_sym, 1),
            occ(&[1, ref_col, ref_col + 6], None, target_sym, 0),
            occ(&[1, call_col, call_col + 6], None, target_sym, 0),
        ],
        &[],
    );
    let scip_path = dir.path().join("calls.scip");
    fs::write(&scip_path, scip_index("rust-analyzer", "1.100", &[doc])).expect("write scip");

    let report = import_scip(dir.path(), &scip_path).expect("import scip");
    assert_eq!(report.edges_imported, 2);

    let file_hash = *blake3::hash(src.as_bytes()).as_bytes();
    let state = read_published_calls(
        dir.path(),
        std::time::Duration::from_secs(5),
        |_, snapshot| snapshot.semantic_edges_to_target(file_hash, 0, 14, 10),
    )
    .expect("read store");
    let edges = unwrap_available(state);
    assert_eq!(edges.len(), 2);
    assert_eq!(
        edges
            .iter()
            .filter(|e| e.kind == SemanticEdgeKind::Reference)
            .count(),
        1
    );
    assert_eq!(
        edges
            .iter()
            .filter(|e| e.kind == SemanticEdgeKind::Call)
            .count(),
        1
    );
    assert!(
        edges
            .iter()
            .all(|e| e.certainty == Certainty::VerifiedStatic)
    );
}

#[test]
fn imports_a_csharp_method_passed_as_a_value_as_a_reference() {
    let dir = tempdir().expect("tempdir");
    let src = "class A { static void Go() { } void M() { Run(A.Go); } }\n";
    fs::write(dir.path().join("a.cs"), src).expect("write source");
    index(dir.path(), &WalkLimits::default()).expect("index");
    let column = |text: &str| u32::try_from(src.find(text).expect("text")).expect("u32");
    let symbol = "scip-dotnet nuget a 1.0 A#Go().";
    let (name, value) = (column("Go()"), column("Go);"));
    let doc = document(
        "a.cs",
        &[
            occ(&[0, name, name + 2], None, symbol, 1),
            occ(&[0, value, value + 2], None, symbol, 0),
        ],
        &[],
    );
    let scip_path = dir.path().join("values.scip");
    fs::write(&scip_path, scip_index("scip-dotnet", "1.0", &[doc])).expect("write scip");
    import_scip(dir.path(), &scip_path).expect("import scip");

    let file_hash = *blake3::hash(src.as_bytes()).as_bytes();
    let state = read_published_calls(
        dir.path(),
        std::time::Duration::from_secs(5),
        |_, snapshot| {
            snapshot.semantic_edges_to_target(
                file_hash,
                0,
                u64::try_from(src.len()).unwrap_or(0),
                10,
            )
        },
    )
    .expect("read store");
    let kinds: Vec<_> = unwrap_available(state)
        .iter()
        .map(|edge| edge.kind)
        .collect();
    assert_eq!(kinds, [SemanticEdgeKind::Reference]);
}
