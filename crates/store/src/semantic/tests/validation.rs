use super::*;

#[test]
fn rejects_invalid_semantic_inputs_without_corrupting_existing_index() -> Result<(), StoreError> {
    let dir = tempdir().expect("create tempdir");
    let mut store = Store::open(&dir.path().join("index.sqlite"))?;
    publish_semantic_files(&mut store)?;
    store.replace_semantic_index(&sample_input("scip:rust"))?;

    let mut bad_extractor = sample_input("");
    bad_extractor.symbols.clear();
    assert!(matches!(
        store.replace_semantic_index(&bad_extractor),
        Err(StoreError::InvalidSemanticInput("extractor"))
    ));

    let mut partial_target = sample_input("scip:rust");
    partial_target.edges[0].target_start = None;
    assert!(matches!(
        store.replace_semantic_index(&partial_target),
        Err(StoreError::InvalidSemanticInput("target_location"))
    ));

    let mut inverted = sample_input("scip:rust");
    inverted.symbols[0].start_byte = 30;
    inverted.symbols[0].end_byte = 25;
    assert!(matches!(
        store.replace_semantic_index(&inverted),
        Err(StoreError::InvalidSemanticInput("byte_range"))
    ));

    let summaries = store.semantic_index_summaries()?;
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].edge_count, 3);
    Ok(())
}

#[test]
fn enforces_metadata_control_chars_unresolved_check_fk_and_restores_busy_timeout()
-> Result<(), StoreError> {
    let dir = tempdir().expect("create tempdir");
    let mut store = Store::open(&dir.path().join("index.sqlite"))?;
    store.replace_semantic_index(&sample_input("scip:rust"))?;

    store.replace_semantic_index(&sample_input("scip:rust"))?;
    let timeout_ms: i64 = store
        .connection
        .pragma_query_value(None, "busy_timeout", |row| row.get(0))?;
    assert_eq!(
        timeout_ms,
        i64::try_from(crate::open::BUSY_TIMEOUT.as_millis())?
    );

    assert!(matches!(
        store.replace_semantic_index(&sample_input("scip:\nrust")),
        Err(StoreError::InvalidSemanticInput("extractor"))
    ));
    let mut bad_tool = sample_input("scip:rust");
    bad_tool.tool_name = Some("rust\x1b[31m".to_owned());
    assert!(matches!(
        store.replace_semantic_index(&bad_tool),
        Err(StoreError::InvalidSemanticInput("tool_name"))
    ));
    let mut bad_ver = sample_input("scip:rust");
    bad_ver.tool_version = Some("1.0\x00".to_owned());
    assert!(matches!(
        store.replace_semantic_index(&bad_ver),
        Err(StoreError::InvalidSemanticInput("tool_version"))
    ));

    let mut bad_unresolved = sample_input("scip:rust");
    bad_unresolved.edges[0].certainty = Certainty::Unresolved;
    assert!(matches!(
        store.replace_semantic_index(&bad_unresolved),
        Err(StoreError::Sqlite(error))
            if error.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation)
    ));

    let index_id: i64 = store.connection.query_row(
        "SELECT id FROM semantic_index WHERE extractor = 'scip:rust'",
        [],
        |row| row.get(0),
    )?;
    let fk_err = store
        .connection
        .execute(
            "INSERT INTO semantic_symbol (index_id, symbol_id, file_hash, start_byte, end_byte)
             VALUES (?1, 999999, ?2, 0, 5)",
            rusqlite::params![index_id, hash(9).as_slice()],
        )
        .expect_err("orphan semantic_symbol FK must fail");
    assert_eq!(
        fk_err.sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation)
    );
    Ok(())
}
