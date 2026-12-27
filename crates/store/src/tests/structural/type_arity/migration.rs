use super::super::receiver_type::{Fixture, seed_index};
use super::*;
use rhumbly_adapters::{ExtractLimits, extractor_for};

pub(super) const FIXTURES: [Fixture; 1] = [(
    "source.cs",
    Language::CSharp,
    "rhumbly.treesitter.csharp/14",
    "class Source<T> : Base<T> { Item Member { get; } void Run(Source<int> x) { x.target(); x.Member.target(); } }
     static class E { static void Ext(this Source<int> s) {} }",
)];

#[test]
fn populated_v7_migrates_and_reextraction_records_arity_on_all_read_paths() -> Result<(), StoreError>
{
    let directory = tempdir().expect("db directory");
    let path = directory.path().join("index.sqlite");
    let files = seed_index(&path, &FIXTURES, 7)?;
    Connection::open(&path)?.execute_batch(
        "UPDATE extraction SET symbol_count = 3;
         INSERT INTO symbol (extraction_id, ordinal, kind, name, start_byte, end_byte,
                             name_start, name_end, value_type)
         SELECT id, 0, 'class', 'Source', 0, 14, 0, 6, NULL FROM extraction
         UNION ALL SELECT id, 1, 'method', 'Run', 0, 14, 0, 3, NULL FROM extraction
         UNION ALL SELECT id, 2, 'property', 'Member', 0, 14, 0, 6, 'Item' FROM extraction;
         INSERT INTO symbol_base (extraction_id, symbol_ordinal, position, name)
         SELECT id, 0, 0, 'Base' FROM extraction;
         UPDATE symbol SET extension_receiver = NULL;
         UPDATE reference SET enclosing_ordinal = 1, receiver_type = 'Source';",
    )?;
    let mut store = Store::open(&path)?;
    assert_eq!(schema_version(&store.connection)?, SCHEMA_VERSION);
    let legacy = FIXTURES.map(|(_, _, extractor, _)| extractor);
    assert_legacy_rows_are_unknown(&mut store, &legacy)?;

    let (_, language, _, source) = FIXTURES[0];
    let extractor = extractor_for(language);
    let result = extractor
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("extract");
    let cached = [CachedExtraction::new(
        files[0].content_hash.expect("fixture digest"),
        extractor.id().as_str().to_owned(),
        language,
        source.len(),
        ExtractionOutcome::Ok(result),
    )];
    let current = [extractor.id().as_str()];
    assert_eq!(current, ["rhumbly.treesitter.csharp/23"]);
    store.publish_with_extractions(None, files, &cached, &HashSet::new(), &current)?;
    assert_arity_rows(&mut store, &current)?;
    let remaining = store.existing_extractions()?;
    assert_eq!(remaining.len(), 1);
    assert!(
        remaining
            .iter()
            .all(|(_, id)| current.contains(&id.as_str()))
    );
    let old_bases: i64 = store.connection.query_row(
        "SELECT count(*) FROM symbol_base b JOIN extraction e ON e.id = b.extraction_id
         WHERE e.extractor = ?1",
        [legacy[0]],
        |row| row.get(0),
    )?;
    assert_eq!(old_bases, 0);
    Ok(())
}

fn assert_legacy_rows_are_unknown(store: &mut Store, ids: &[&str]) -> Result<(), StoreError> {
    store
        .read_calls(ids, QUERY_TIMEOUT, |snapshot| {
            let query = SymbolQuery {
                name: "Source",
                ignore_case: false,
                kinds: &[SymbolKind::Class],
            };
            let found = snapshot.definitions(&query, Some(Language::CSharp), 10)?;
            assert_eq!(found.definitions[0].type_arity, None);
            assert_eq!(
                snapshot.type_bases(found.definitions[0].extraction_id, 0)?,
                ["Base"]
            );
            let sites = snapshot.references("target", false, Some(Language::CSharp), 10)?;
            assert_eq!(
                sites.sites[0].reference.receiver_type.as_deref(),
                Some("Source")
            );
            Ok(())
        })?
        .expect("published snapshot");
    Ok(())
}

fn assert_arity_rows(store: &mut Store, ids: &[&str]) -> Result<(), StoreError> {
    store
        .read_calls(ids, QUERY_TIMEOUT, |snapshot| {
            let class = SymbolQuery {
                name: "Source",
                ignore_case: false,
                kinds: &[SymbolKind::Class],
            };
            let by_name = snapshot.definitions(&class, Some(Language::CSharp), 10)?;
            let in_file = snapshot.file_definitions(
                &RelativePath::new("source.cs")?,
                Language::CSharp,
                10,
            )?;
            let in_file_class = in_file
                .definitions
                .iter()
                .find(|row| row.symbol.name == "Source")
                .expect("class by file");
            for row in [&by_name.definitions[0], in_file_class] {
                assert_eq!(row.type_arity, Some(1));
            }
            let extension = in_file
                .definitions
                .iter()
                .find(|row| row.symbol.name == "Ext")
                .expect("extension by file");
            assert_eq!(extension.extension_receiver.as_deref(), Some("Source`1"));
            assert_eq!(extension.type_arity, None);
            let member = in_file
                .definitions
                .iter()
                .find(|row| row.symbol.name == "Member")
                .expect("member by file");
            assert_eq!(member.value_type.as_deref(), Some("Item`0"));
            // The declaring type's arity is read from the parent row on both definition paths.
            assert_eq!(member.owner_type_arity, Some(1));
            let members = SymbolQuery {
                name: "Member",
                ignore_case: false,
                kinds: &[],
            };
            let by_name_member = snapshot.definitions(&members, Some(Language::CSharp), 10)?;
            assert_eq!(by_name_member.definitions[0].owner_type_arity, Some(1));
            assert_eq!(in_file_class.owner_type_arity, None);
            assert_eq!(
                snapshot.type_bases(
                    by_name.definitions[0].extraction_id,
                    by_name.definitions[0].ordinal
                )?,
                ["Base`1"]
            );
            let sites = snapshot.references("target", false, Some(Language::CSharp), 10)?;
            assert_eq!(sites.invalid, 0);
            let outgoing = snapshot.by_extraction(sites.sites[0].extraction_id, 10)?;
            let stored: Vec<_> = sites
                .sites
                .iter()
                .map(|site| &site.reference)
                .chain(&outgoing.references)
                .collect();
            let evidence: Vec<_> = stored
                .iter()
                .map(|row| (row.receiver_type.as_deref(), row.receiver_path.as_deref()))
                .collect();
            assert_eq!(
                evidence,
                [
                    (Some("Source`1"), None),
                    (None, Some("Source`1.Member")),
                    (Some("Source`1"), None),
                    (None, Some("Source`1.Member")),
                ]
            );
            Ok(())
        })?
        .expect("published snapshot");
    Ok(())
}
