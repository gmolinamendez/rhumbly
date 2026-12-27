use super::super::receiver_type::{Fixture, seed_index};
use super::*;
use rhumbly_adapters::{ExtractLimits, extractor_for};

pub(super) const FIXTURES: [Fixture; 2] = [
    (
        "source.cs",
        Language::CSharp,
        "rhumbly.treesitter.csharp/12",
        "class Source { void Run(int n, int other = 0) { target(n); } }",
    ),
    (
        "source.php",
        Language::Php,
        "rhumbly.treesitter.php/12",
        "<?php function Run($n, ...$other) { target($n); }",
    ),
];

#[test]
fn populated_v6_migrates_and_reextracts_arity_on_all_read_paths() -> Result<(), StoreError> {
    let directory = tempdir().expect("db directory");
    let path = directory.path().join("index.sqlite");
    let files = seed_index(&path, &FIXTURES, 6)?;
    Connection::open(&path)?.execute_batch(
        "UPDATE extraction SET symbol_count = 1;
         INSERT INTO symbol (extraction_id, ordinal, kind, name, start_byte, end_byte,
                             name_start, name_end)
         SELECT id, 0, 'function', 'Run', 0, 14, 0, 3 FROM extraction;
         UPDATE reference SET enclosing_ordinal = 0;",
    )?;
    let mut store = Store::open(&path)?;
    assert_eq!(schema_version(&store.connection)?, SCHEMA_VERSION);
    let legacy = FIXTURES.map(|(_, _, extractor, _)| extractor);
    assert_round_trip(&mut store, &legacy, false)?;

    let cached: Vec<_> = files
        .iter()
        .zip(FIXTURES)
        .map(|(file, (_, language, _, source))| {
            let extractor = extractor_for(language);
            let result = extractor
                .extract(source.as_bytes(), &ExtractLimits::default())
                .expect("extract");
            CachedExtraction::new(
                file.content_hash.expect("fixture digest"),
                extractor.id().as_str().to_owned(),
                language,
                source.len(),
                ExtractionOutcome::Ok(result),
            )
        })
        .collect();
    let current = FIXTURES.map(|(_, language, _, _)| extractor_for(language).id().as_str());
    assert_eq!(
        current,
        ["rhumbly.treesitter.csharp/23", "rhumbly.treesitter.php/20"]
    );
    store.publish_with_extractions(None, files, &cached, &HashSet::new(), &current)?;
    assert_round_trip(&mut store, &current, true)?;
    let remaining = store.existing_extractions()?;
    assert_eq!(remaining.len(), current.len());
    assert!(
        remaining
            .iter()
            .all(|(_, id)| current.contains(&id.as_str()))
    );
    Ok(())
}

fn assert_round_trip(store: &mut Store, ids: &[&str], new: bool) -> Result<(), StoreError> {
    store
        .read_calls(ids, QUERY_TIMEOUT, |snapshot| {
            let query = SymbolQuery {
                name: "Run",
                ignore_case: false,
                kinds: &[],
            };
            for (path, language, _, _) in FIXTURES {
                let definitions = snapshot.definitions(&query, Some(language), 10)?;
                let in_file = snapshot.file_definitions(&RelativePath::new(path)?, language, 10)?;
                let incoming = snapshot.references("target", false, Some(language), 10)?;
                let incoming = &incoming.sites[0];
                let outgoing = snapshot.by_extraction(incoming.extraction_id, 10)?;
                let min = new.then_some(1);
                let max = (new && language == Language::CSharp).then_some(2);
                for row in [
                    &definitions.definitions[0],
                    in_file
                        .definitions
                        .iter()
                        .find(|row| row.symbol.name == "Run")
                        .expect("Run by file"),
                    incoming.enclosing.as_ref().expect("Run by reference"),
                ] {
                    assert_eq!((row.param_min, row.param_max), (min, max));
                }
                assert_eq!(outgoing.references[0].argument_count, min);
                assert_eq!(incoming.reference.argument_count, min);
            }
            Ok(())
        })?
        .expect("published snapshot");
    Ok(())
}
