use super::{
    receiver_type::{Fixture, seed_index},
    *,
};
use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{Extraction, ReceiverKind};

const FIXTURE: [Fixture; 1] = [(
    "entry.php",
    Language::Php,
    "rhumbly.treesitter.php/12",
    r"<?php use App\Post; Post::find();",
)];

fn stored_class(store: &Store) -> Result<Option<String>, StoreError> {
    Ok(store.connection.query_row(
        "SELECT receiver_class FROM reference WHERE receiver_class IS NOT NULL
         UNION ALL SELECT NULL LIMIT 1",
        [],
        |row| row.get(0),
    )?)
}

/// Publishes the fixture after `change` edits its only reference.
fn publish(
    store: &mut Store,
    files: Vec<FileRecord>,
    change: impl FnOnce(&mut Extraction),
) -> Result<(), StoreError> {
    let (_, language, _, source) = FIXTURE[0];
    let extractor = extractor_for(language);
    let mut extraction = extractor
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("fixture extraction");
    change(&mut extraction);
    let cached = CachedExtraction::new(
        files[0].content_hash.expect("fixture digest"),
        extractor.id().as_str().to_owned(),
        language,
        source.len(),
        ExtractionOutcome::Ok(extraction),
    );
    let current = [extractor.id().as_str()];
    store.publish_with_extractions(None, files, &[cached], &HashSet::new(), &current)?;
    Ok(())
}

#[test]
fn an_older_index_gains_the_written_class_when_it_is_extracted_again() -> Result<(), StoreError> {
    let directory = tempdir().expect("db directory");
    let path = directory.path().join("index.sqlite");
    let files = seed_index(&path, &FIXTURE, 6)?;
    let mut store = Store::open(&path)?;
    assert_eq!(schema_version(&store.connection)?, SCHEMA_VERSION);
    assert_eq!(stored_class(&store)?, None);

    publish(&mut store, files, |_| {})?;

    assert_eq!(stored_class(&store)?.as_deref(), Some(r"App\Post"));
    let on_expression = store.connection.execute(
        "UPDATE reference SET receiver = 'expression', qualifier = NULL",
        [],
    );
    assert!(
        on_expression.is_err(),
        "an expression needs a receiver path to carry a class"
    );
    let empty = store
        .connection
        .execute("UPDATE reference SET receiver_class = ''", []);
    assert!(empty.is_err(), "an empty class is not a name");
    Ok(())
}

#[test]
fn an_invalid_class_is_dropped_without_losing_the_call() -> Result<(), StoreError> {
    for invalid in ["a".repeat(1025), String::new(), r"App\\Post".to_owned()] {
        let directory = tempdir().expect("db directory");
        let path = directory.path().join("index.sqlite");
        let files = seed_index(&path, &FIXTURE, 6)?;
        let mut store = Store::open(&path)?;

        publish(&mut store, files, |extraction| {
            extraction.references[0].receiver_class = Some(invalid);
        })?;

        assert_eq!(stored_class(&store)?, None);
    }
    Ok(())
}

#[test]
fn an_expression_keeps_the_class_only_with_its_receiver_path() -> Result<(), StoreError> {
    for (receiver_path, expected) in [(Some("@type:Post.make()"), Some("Post")), (None, None)] {
        let directory = tempdir().expect("db directory");
        let path = directory.path().join("index.sqlite");
        let files = seed_index(&path, &FIXTURE, 6)?;
        let mut store = Store::open(&path)?;

        publish(&mut store, files, |extraction| {
            let reference = &mut extraction.references[0];
            reference.receiver = ReceiverKind::Expression;
            reference.qualifier = None;
            reference.receiver_path = receiver_path.map(str::to_owned);
            reference.receiver_class = Some("Post".to_owned());
        })?;

        assert_eq!(stored_class(&store)?.as_deref(), expected);
    }
    Ok(())
}
