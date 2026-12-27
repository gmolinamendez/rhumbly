use super::*;
use rhumbly_workspace::discover;
use std::{fs, time::Duration};
use tempfile::{TempDir, tempdir};

const SOURCE: &[u8] = b"fn main() {}\n";

fn fixture() -> anyhow::Result<(TempDir, Workspace, RelativePath)> {
    let directory = tempdir()?;
    fs::write(directory.path().join("main.rs"), SOURCE)?;
    let workspace = discover(directory.path())?;
    Ok((directory, workspace, RelativePath::new("main.rs")?))
}

fn span(name: &str) -> RawSpan {
    RawSpan {
        span_id: "01".to_owned(),
        parent_span_id: None,
        name: name.to_owned(),
        file_path: Some("main.rs".to_owned()),
        function: None,
        line: Some(1),
        byte_range: None,
        file_hash: None,
        start_ns: 1,
        end_ns: 2,
        redactions: 0,
    }
}

#[test]
fn unsafe_span_names_are_redacted_and_counted() -> anyhow::Result<()> {
    let (_directory, workspace, path) = fixture()?;
    let deadline = Instant::now() + Duration::from_secs(60);
    let eligible = BTreeSet::from([path]);

    let map = |name| map_spans(&workspace, &eligible, &[], &[], vec![span(name)], deadline);

    let redacted = map("ghp_abcdefghijklmnop")?;
    assert_eq!(redacted[0].span_name, span_name::REDACTED);
    assert_eq!(redacted[0].redactions, 1);
    let kept = map("worker.run")?;
    assert_eq!(kept[0].span_name, "worker.run");
    assert_eq!(kept[0].redactions, 0);
    Ok(())
}

#[test]
fn mapping_fails_once_its_deadline_passes() -> anyhow::Result<()> {
    let (_directory, workspace, path) = fixture()?;
    let eligible = BTreeSet::from([path]);
    let result = map_spans(
        &workspace,
        &eligible,
        &[],
        &[],
        vec![span("main")],
        Instant::now(),
    );
    assert!(result.is_err());
    Ok(())
}
