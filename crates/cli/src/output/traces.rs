use super::{Output, escaped};
use rhumbly_store::{ObservationIngest, ObservationList, ObservationRecord};
use serde::Serialize;
use std::{fmt::Write, io::Write as IoWrite};

#[derive(Serialize)]
struct IngestFields<'a> {
    evidence_kind: &'static str,
    snapshot_id: i64,
    trace_source: &'a str,
    trace_digest: String,
    observations: usize,
    already_ingested: bool,
    redactions: u32,
}

#[derive(Serialize)]
struct ListFields<'a> {
    evidence_kind: &'static str,
    observations: Vec<ObservedFields<'a>>,
    truncated: bool,
}

#[derive(Serialize)]
pub(super) struct ObservedSection<'a> {
    evidence_kind: &'static str,
    observations: Vec<ObservedFields<'a>>,
    truncated: bool,
}

#[derive(Serialize)]
struct ObservedFields<'a> {
    evidence_kind: &'static str,
    snapshot_id: i64,
    revision: Option<&'a str>,
    trace_source: &'a str,
    span_id: &'a str,
    parent_span_id: Option<&'a str>,
    kind: &'a str,
    span_name: &'a str,
    source_id: Option<&'a str>,
    target_id: Option<&'a str>,
    file_path: Option<&'a str>,
    file_hash: Option<String>,
    byte_range: Option<[u64; 2]>,
    line: Option<u32>,
    extractor: &'a str,
    certainty: &'a str,
    span_count: u32,
    first_seen_ns: i64,
    last_seen_ns: i64,
    stale: bool,
}

impl<'a> ObservedSection<'a> {
    pub(super) fn new(list: &'a ObservationList, budget: usize) -> anyhow::Result<Self> {
        let mut remaining = budget;
        let mut observations = Vec::new();
        let mut truncated = list.truncated;
        for observation in &list.observations {
            let fields = ObservedFields::from(observation);
            let size = serde_json::to_vec(&fields)?.len().saturating_add(1);
            if size > remaining {
                truncated = true;
                break;
            }
            remaining -= size;
            observations.push(fields);
        }
        Ok(Self {
            evidence_kind: "observed_runtime",
            observations,
            truncated,
        })
    }

    pub(super) fn compact(&self) -> String {
        let mut text = String::from("observed runtime:");
        if self.observations.is_empty() {
            text.push_str(" none");
        }
        for observation in &self.observations {
            let _ = write!(
                text,
                "\n  {}  {}  {}{}",
                observation
                    .file_path
                    .map(escaped)
                    .unwrap_or_else(|| "-".to_owned()),
                escaped(observation.span_name),
                observation.certainty,
                if observation.stale { "  stale" } else { "" },
            );
        }
        if self.truncated {
            text.push_str("\n  truncated");
        }
        text
    }

    pub(super) fn is_empty(&self) -> bool {
        self.observations.is_empty() && !self.truncated
    }
}

impl<W: IoWrite> Output<W> {
    pub(crate) fn traces_ingested(
        &mut self,
        snapshot_id: i64,
        trace_source: &str,
        digest: &[u8; 32],
        ingestion: &ObservationIngest,
        redactions: u32,
    ) -> anyhow::Result<()> {
        let digest = blake3::Hash::from_bytes(*digest).to_hex().to_string();
        self.emit(
            "rhumbly.traces.ingest.v1",
            IngestFields {
                evidence_kind: "observed_runtime",
                snapshot_id,
                trace_source,
                trace_digest: digest.clone(),
                observations: ingestion.recorded,
                already_ingested: ingestion.already_ingested,
                redactions,
            },
            format_args!(
                "traces: {} observations  snapshot {}  {}{}  {} redactions",
                ingestion.recorded,
                snapshot_id,
                escaped(trace_source),
                if ingestion.already_ingested {
                    "  already ingested"
                } else {
                    ""
                },
                redactions
            ),
        )?;
        Ok(())
    }

    pub(crate) fn traces_listed(&mut self, list: &ObservationList) -> anyhow::Result<()> {
        let fields = ListFields {
            evidence_kind: "observed_runtime",
            observations: list.observations.iter().map(ObservedFields::from).collect(),
            truncated: list.truncated,
        };
        let compact = ObservedSection::new(list, usize::MAX)?.compact();
        self.emit("rhumbly.traces.list.v1", fields, format_args!("{compact}"))?;
        Ok(())
    }
}

impl<'a> From<&'a ObservationRecord> for ObservedFields<'a> {
    fn from(observation: &'a ObservationRecord) -> Self {
        Self {
            evidence_kind: "observed_runtime",
            snapshot_id: observation.snapshot_id,
            revision: observation.revision.as_deref(),
            trace_source: &observation.trace_source,
            span_id: &observation.span_id,
            parent_span_id: observation.parent_span_id.as_deref(),
            kind: &observation.kind,
            span_name: &observation.span_name,
            source_id: observation.source_id.as_deref(),
            target_id: observation.target_id.as_deref(),
            file_path: observation.file_path.as_ref().map(|path| path.as_str()),
            file_hash: observation.file_hash.map(|hash| hash.to_string()),
            byte_range: observation.byte_range.map(|(start, end)| [start, end]),
            line: observation.line,
            extractor: &observation.extractor,
            certainty: &observation.certainty,
            span_count: observation.span_count,
            first_seen_ns: observation.first_seen_ns,
            last_seen_ns: observation.last_seen_ns,
            stale: observation.stale,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rhumbly_core::RelativePath;

    #[test]
    fn compact_observation_escapes_paths_and_span_names() -> Result<(), Box<dyn std::error::Error>>
    {
        let observation = ObservationRecord {
            snapshot_id: 1,
            trace_source: "trace.json".to_owned(),
            span_id: "01".to_owned(),
            parent_span_id: None,
            kind: "span".to_owned(),
            span_name: "run\u{202e}now".to_owned(),
            source_id: None,
            target_id: None,
            file_path: Some(RelativePath::new("src/\u{202e}.rs")?),
            file_hash: None,
            byte_range: None,
            line: None,
            certainty: "unresolved".to_owned(),
            extractor: "rhumbly.trace.otlp-json/1".to_owned(),
            revision: None,
            span_count: 1,
            first_seen_ns: 1,
            last_seen_ns: 1,
            stale: false,
        };
        let list = ObservationList {
            observations: vec![observation],
            truncated: false,
        };
        let compact = ObservedSection::new(&list, usize::MAX)?.compact();

        assert!(compact.contains(r"src/\u{202e}.rs"));
        assert!(compact.contains(r"run\u{202e}now"));
        Ok(())
    }
}
