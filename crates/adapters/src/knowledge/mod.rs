//! Bounded extraction of explicit document facts and candidate symbol citations.
mod declarations;
mod mapping;
mod markdown;
mod tokens;

#[cfg(test)]
mod tests;

use rhumbly_core::{ByteRange, Certainty};
use serde::Serialize;
use std::{
    ops::Range,
    path::Path,
    str::FromStr,
    time::{Duration, Instant},
};

macro_rules! kinds {
    ($($variant:ident => $label:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
        pub enum KnowledgeKind { $(#[serde(rename = $label)] $variant),+ }
        impl KnowledgeKind {
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $label),+ }
            }
        }
        impl FromStr for KnowledgeKind {
            type Err = &'static str;
            fn from_str(text: &str) -> Result<Self, Self::Err> {
                match text { $($label => Ok(Self::$variant)),+, _ => Err(concat!("expected one of: ", $($label, " "),+)) }
            }
        }
    };
}

kinds! {
    Heading => "heading", Adr => "adr", Citation => "citation", ApiPath => "api_path",
    ApiOperation => "api_operation", Schema => "schema", GraphqlType => "graphql_type",
    GraphqlOperation => "graphql_operation", Package => "package", Message => "message",
    Enum => "enum", Service => "service", Rpc => "rpc", Table => "table", View => "view",
    MaterializedView => "materialized_view", Index => "index", ConfigKey => "config_key",
}

#[derive(Clone, Debug)]
pub struct KnowledgeLimits {
    pub max_input_bytes: usize,
    pub max_items: usize,
    pub max_citations: usize,
    pub max_depth: usize,
    pub timeout: Duration,
}

impl Default for KnowledgeLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: 1024 * 1024,
            max_items: 512,
            max_citations: 128,
            max_depth: 32,
            timeout: Duration::from_secs(1),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct KnowledgeItem {
    pub kind: KnowledgeKind,
    pub qualified_name: String,
    #[serde(serialize_with = "serialize_range")]
    pub byte_range: ByteRange,
    pub certainty: Certainty,
    pub extractor: &'static str,
}

/// Serializes a half-open source range for the knowledge wire format.
pub fn serialize_range<S: serde::Serializer>(
    range: &ByteRange,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeStruct;
    let mut fields = serializer.serialize_struct("ByteRange", 2)?;
    fields.serialize_field("start", &range.start())?;
    fields.serialize_field("end", &range.end())?;
    fields.end()
}

#[derive(Debug, Default)]
pub struct KnowledgeExtraction {
    pub items: Vec<KnowledgeItem>,
    pub partial: bool,
}

struct Collector<'a> {
    limits: &'a KnowledgeLimits,
    started: Instant,
    result: KnowledgeExtraction,
    citations: usize,
    extractor: &'static str,
}

impl Collector<'_> {
    fn expired(&mut self) -> bool {
        let expired = self.started.elapsed() >= self.limits.timeout;
        self.result.partial |= expired;
        expired
    }

    fn depth_allowed(&mut self, depth: usize) -> bool {
        let allowed = depth <= self.limits.max_depth;
        self.result.partial |= !allowed;
        allowed
    }

    fn emit(&mut self, kind: KnowledgeKind, name: &str, range: Range<usize>) {
        let citation = kind == KnowledgeKind::Citation;
        if self.expired()
            || self.result.items.len() >= self.limits.max_items
            || (citation && self.citations >= self.limits.max_citations)
            || name.len() > 1024
        {
            self.result.partial = true;
            return;
        }
        if let Ok(byte_range) = ByteRange::new(range.start as u64, range.end as u64) {
            self.citations += usize::from(citation);
            self.result.items.push(KnowledgeItem {
                kind,
                qualified_name: name.to_owned(),
                byte_range,
                extractor: self.extractor,
                certainty: if citation {
                    Certainty::Candidate
                } else {
                    Certainty::Explicit
                },
            });
        }
    }
}

fn extension(path: &str) -> String {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

pub fn supports_path(path: &str) -> bool {
    matches!(
        extension(path).as_str(),
        "md" | "markdown" | "json" | "yaml" | "yml" | "toml" | "graphql" | "gql" | "proto" | "sql"
    )
}

pub fn extract(path: &str, source: &[u8], limits: &KnowledgeLimits) -> KnowledgeExtraction {
    let mut collector = Collector {
        limits,
        started: Instant::now(),
        result: KnowledgeExtraction::default(),
        citations: 0,
        extractor: "",
    };
    if source.len() > limits.max_input_bytes || collector.expired() {
        collector.result.partial = true;
        return collector.result;
    }
    let Ok(source) = std::str::from_utf8(source) else {
        collector.result.partial = true;
        return collector.result;
    };
    match extension(path).as_str() {
        "md" | "markdown" => markdown::extract(path, source, &mut collector),
        "graphql" | "gql" => {
            declarations::extract(source, declarations::Language::Graphql, &mut collector)
        }
        "proto" => declarations::extract(source, declarations::Language::Protobuf, &mut collector),
        "sql" => declarations::extract(source, declarations::Language::Sql, &mut collector),
        format @ ("json" | "yaml" | "yml" | "toml") => {
            mapping::extract(source, format, &mut collector)
        }
        _ => {}
    }
    collector.expired();
    collector.result
}
