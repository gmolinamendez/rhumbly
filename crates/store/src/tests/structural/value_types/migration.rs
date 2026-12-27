use super::super::{
    receiver_type::{Fixture, seed_index},
    *,
};
use rhumbly_adapters::{ExtractLimits, extractor_for};

const V5_FIXTURES: [Fixture; 2] = [
    (
        "test.cs",
        Language::CSharp,
        "rhumbly.treesitter.csharp/8",
        "class Source { Item Member { get; } Item Run(Source x) { x.Member.Target(); return null; } }",
    ),
    (
        "test.php",
        Language::Php,
        "rhumbly.treesitter.php/9",
        "<?php class Source { public Item $Member; function Run(Source $x): Item { $x->Member->Target(); } }",
    ),
];

#[test]
fn populated_v5_migrates_and_reextracts_value_types_and_receiver_paths() -> Result<(), StoreError> {
    let directory = tempdir().expect("db directory");
    let path = directory.path().join("index.sqlite");
    let files = seed_index(&path, &V5_FIXTURES, 5)?;
    populate_v5(&Connection::open(&path)?)?;
    let mut store = Store::open(&path)?;
    assert_eq!(schema_version(&store.connection)?, SCHEMA_VERSION);
    let legacy = V5_FIXTURES.map(|(_, _, extractor, _)| extractor);
    assert_round_trip(&mut store, &legacy, None, None)?;
    let cached = files
        .iter()
        .zip(V5_FIXTURES)
        .map(|(file, (_, language, _, source))| {
            let extractor = extractor_for(language);
            let result = extractor
                .extract(source.as_bytes(), &ExtractLimits::default())
                .expect("fixture extraction");
            CachedExtraction::new(
                file.content_hash.expect("fixture digest"),
                extractor.id().as_str().to_owned(),
                language,
                source.len(),
                ExtractionOutcome::Ok(result),
            )
        })
        .collect::<Vec<_>>();
    let current = V5_FIXTURES.map(|(_, language, _, _)| extractor_for(language).id().as_str());
    assert_eq!(
        current,
        ["rhumbly.treesitter.csharp/23", "rhumbly.treesitter.php/20"]
    );
    store.publish_with_extractions(None, files, &cached, &HashSet::new(), &current)?;
    assert_round_trip(&mut store, &current, Some("Item"), Some("Source.Member"))?;
    let remaining = store.existing_extractions()?;
    assert_eq!(remaining.len(), 2);
    assert!(
        remaining
            .iter()
            .all(|(_, id)| current.contains(&id.as_str()))
    );
    Ok(())
}

/// C# type hints keep their generic arity: the head of the text gains the non-generic suffix.
fn written(language: Language, text: &str) -> String {
    if language != Language::CSharp {
        return text.to_owned();
    }
    let head_end = text.find('.').unwrap_or(text.len());
    format!("{}`0{}", &text[..head_end], &text[head_end..])
}

fn populate_v5(connection: &Connection) -> Result<(), StoreError> {
    connection.execute_batch(
        "UPDATE extraction SET symbol_count = 2;
         INSERT INTO symbol (extraction_id, ordinal, kind, name, start_byte, end_byte,
                             name_start, name_end)
         SELECT id, 0, 'property', 'Member', 0, 14, 0, 6 FROM extraction
         UNION ALL SELECT id, 1, 'method', 'Run', 0, 14, 0, 3 FROM extraction;
         UPDATE reference SET name = 'Target', enclosing_ordinal = 1;",
    )?;
    Ok(())
}

fn assert_round_trip(
    store: &mut Store,
    ids: &[&str],
    value_type: Option<&str>,
    path: Option<&str>,
) -> Result<(), StoreError> {
    store
        .read_calls(ids, QUERY_TIMEOUT, |snapshot| {
            let query = SymbolQuery {
                name: "Member",
                ignore_case: false,
                kinds: &[SymbolKind::Property],
            };
            for (file_path, language, _, _) in V5_FIXTURES {
                let value_type = value_type.map(|text| written(language, text));
                let value_type = value_type.as_deref();
                let path = path.map(|text| written(language, text));
                let path = path.as_deref();
                let member = snapshot.definitions(&query, Some(language), 10)?;
                let in_file =
                    snapshot.file_definitions(&RelativePath::new(file_path)?, language, 10)?;
                let file_member = in_file
                    .definitions
                    .iter()
                    .find(|row| row.symbol.name == "Member")
                    .expect("property by file");
                assert_eq!(member.definitions.len(), 1);
                assert_eq!(member.definitions[0].value_type.as_deref(), value_type);
                assert_eq!(file_member.value_type.as_deref(), value_type);
                let sites = snapshot.references("Target", false, Some(language), 10)?;
                let outgoing = snapshot.by_extraction(file_member.extraction_id, 10)?;
                assert_eq!(sites.invalid + outgoing.invalid, 0);
                assert_eq!(sites.sites.len(), 1);
                let incoming = &sites.sites[0];
                assert_eq!(
                    incoming
                        .enclosing
                        .as_ref()
                        .expect("owner")
                        .value_type
                        .as_deref(),
                    value_type
                );
                assert_eq!(incoming.reference.receiver_path.as_deref(), path);
                assert_eq!(
                    outgoing
                        .references
                        .iter()
                        .find(|row| row.name == "Target")
                        .expect("outgoing call")
                        .receiver_path
                        .as_deref(),
                    path
                );
            }
            Ok(())
        })?
        .expect("published snapshot");
    Ok(())
}
