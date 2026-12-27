use serde_json::Value;
use std::collections::BTreeMap;

pub(super) const MAX_FILE_BYTES: usize = 10 * 1024 * 1024;
pub(super) const MAX_SPANS: usize = 100_000;
const MAX_ATTRIBUTES_PER_SPAN: usize = 1_000;
const MAX_NAME_BYTES: usize = 512;

#[derive(Debug)]
pub(super) struct RawSpan {
    pub(super) span_id: String,
    pub(super) parent_span_id: Option<String>,
    /// Untrusted; `mapping` redacts it before it can be stored.
    pub(super) name: String,
    pub(super) file_path: Option<String>,
    pub(super) function: Option<String>,
    pub(super) line: Option<u32>,
    pub(super) byte_range: Option<(u64, u64)>,
    pub(super) file_hash: Option<String>,
    pub(super) start_ns: i64,
    pub(super) end_ns: i64,
    pub(super) redactions: u32,
}

pub(super) fn parse(bytes: &[u8]) -> Result<Vec<RawSpan>, String> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err("trace file exceeds the 10 MiB limit".to_owned());
    }
    let document: Value = serde_json::from_slice(bytes)
        .map_err(|_| "trace file is not valid OTLP JSON".to_owned())?;
    let resource_spans = document
        .get("resourceSpans")
        .and_then(Value::as_array)
        .ok_or_else(|| "OTLP JSON is missing resourceSpans".to_owned())?;
    let mut spans = Vec::new();
    for resource in resource_spans {
        let scopes = resource
            .get("scopeSpans")
            .and_then(Value::as_array)
            .ok_or_else(|| "OTLP resource is missing scopeSpans".to_owned())?;
        for scope in scopes {
            let rows = scope
                .get("spans")
                .and_then(Value::as_array)
                .ok_or_else(|| "OTLP scope is missing spans".to_owned())?;
            if spans.len().saturating_add(rows.len()) > MAX_SPANS {
                return Err("trace contains more than 100000 spans".to_owned());
            }
            spans.extend(rows.iter().map(parse_span).collect::<Result<Vec<_>, _>>()?);
        }
    }
    Ok(spans)
}

fn parse_span(value: &Value) -> Result<RawSpan, String> {
    let span_id = bounded_text(value, "spanId", 64)?
        .ok_or_else(|| "OTLP span is missing spanId".to_owned())?;
    if !span_id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("OTLP spanId must be hexadecimal".to_owned());
    }
    let name = bounded_text(value, "name", MAX_NAME_BYTES)?
        .ok_or_else(|| "OTLP span is missing a name".to_owned())?;
    let parent_span_id = bounded_text(value, "parentSpanId", 64)?;
    if parent_span_id
        .as_ref()
        .is_some_and(|parent| !parent.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err("OTLP parentSpanId must be hexadecimal".to_owned());
    }
    let attributes = attributes(value)?;
    let allowed_attributes = [
        "code.filepath",
        "code.function",
        "code.lineno",
        "code.line",
        "code.start_byte",
        "code.startByte",
        "code.end_byte",
        "code.endByte",
        "code.filehash",
        "code.file_hash",
    ];
    let redactions = u32::try_from(
        attributes
            .keys()
            .filter(|key| !allowed_attributes.contains(&key.as_str()))
            .count(),
    )
    .unwrap_or(u32::MAX);
    let start_byte = number(&attributes, &["code.start_byte", "code.startByte"]);
    let end_byte = number(&attributes, &["code.end_byte", "code.endByte"]);
    let byte_range = match (start_byte, end_byte) {
        (Some(start), Some(end)) if end > start => Some((start, end)),
        (None, None) => None,
        _ => return Err("OTLP code byte range is invalid".to_owned()),
    };
    let start_ns = timestamp(value, "startTimeUnixNano")?;
    let end_ns = timestamp(value, "endTimeUnixNano")?;
    if end_ns < start_ns {
        return Err("OTLP span timestamps are out of order".to_owned());
    }
    Ok(RawSpan {
        span_id,
        parent_span_id,
        name,
        file_path: text(&attributes, &["code.filepath"]),
        function: text(&attributes, &["code.function"]),
        line: number(&attributes, &["code.lineno", "code.line"])
            .and_then(|line| u32::try_from(line).ok())
            .filter(|line| *line > 0),
        byte_range,
        file_hash: text(&attributes, &["code.filehash", "code.file_hash"]),
        start_ns,
        end_ns,
        redactions,
    })
}

fn attributes(value: &Value) -> Result<BTreeMap<String, Value>, String> {
    let Some(attributes) = value.get("attributes") else {
        return Ok(BTreeMap::new());
    };
    let attributes = attributes
        .as_array()
        .ok_or_else(|| "OTLP span attributes must be an array".to_owned())?;
    if attributes.len() > MAX_ATTRIBUTES_PER_SPAN {
        return Err("OTLP span has too many attributes".to_owned());
    }
    let mut values = BTreeMap::new();
    for attribute in attributes {
        let Some(key) = attribute.get("key").and_then(Value::as_str) else {
            continue;
        };
        let Some(value) = attribute.get("value") else {
            continue;
        };
        let value = value
            .get("stringValue")
            .or_else(|| value.get("intValue"))
            .cloned()
            .unwrap_or(Value::Null);
        values.entry(key.to_owned()).or_insert(value);
    }
    Ok(values)
}

fn bounded_text(value: &Value, key: &str, max_bytes: usize) -> Result<Option<String>, String> {
    let Some(value) = value.get(key).and_then(Value::as_str) else {
        return Ok(None);
    };
    if value.is_empty() || value.len() > max_bytes || value.chars().any(char::is_control) {
        return Err(format!("OTLP {key} exceeds its allowed size"));
    }
    Ok(Some(value.to_owned()))
}

fn text(attributes: &BTreeMap<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        attributes
            .get(*key)
            .and_then(Value::as_str)
            .filter(|value| {
                !value.is_empty() && value.len() <= 4096 && !value.chars().any(char::is_control)
            })
            .map(str::to_owned)
    })
}

fn number(attributes: &BTreeMap<String, Value>, keys: &[&str]) -> Option<u64> {
    keys.iter().find_map(|key| {
        attributes.get(*key).and_then(|value| {
            value
                .as_u64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        })
    })
}

fn timestamp(value: &Value, key: &str) -> Result<i64, String> {
    value
        .get(key)
        .and_then(|value| {
            value
                .as_u64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        })
        .ok_or_else(|| format!("OTLP span is missing a valid {key}"))
        .and_then(|value| {
            i64::try_from(value).map_err(|_| format!("OTLP {key} exceeds the supported range"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn parses_only_location_attributes() -> Result<(), String> {
        let input = br#"{"resourceSpans":[{"scopeSpans":[{"spans":[{"spanId":"0123456789abcdef","name":"call token=private","startTimeUnixNano":"10","endTimeUnixNano":"20","attributes":[{"key":"code.filepath","value":{"stringValue":"src/main.rs"}},{"key":"code.lineno","value":{"intValue":"4"}},{"key":"custom.secret","value":{"stringValue":"do-not-store"}}]}]}]}]}"#;
        let spans = parse(input)?;
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].file_path.as_deref(), Some("src/main.rs"));
        assert_eq!(spans[0].line, Some(4));
        assert_eq!(spans[0].redactions, 1);
        Ok(())
    }

    #[test]
    fn parser_rejects_control_characters_in_text_fields() -> Result<(), String> {
        let span_name = br#"{"resourceSpans":[{"scopeSpans":[{"spans":[{"spanId":"01","name":"call\nname","startTimeUnixNano":"10","endTimeUnixNano":"20"}]}]}]}"#;
        let path = br#"{"resourceSpans":[{"scopeSpans":[{"spans":[{"spanId":"01","name":"call","startTimeUnixNano":"10","endTimeUnixNano":"20","attributes":[{"key":"code.filepath","value":{"stringValue":"src/\u001b.rs"}}]}]}]}]}"#;
        assert!(parse(span_name).is_err());
        assert_eq!(parse(path)?[0].file_path, None);
        Ok(())
    }

    #[test]
    fn parser_rejects_files_and_span_counts_over_limits() {
        assert!(parse(&vec![b' '; MAX_FILE_BYTES + 1]).is_err());
        let too_many = format!(
            r#"{{"resourceSpans":[{{"scopeSpans":[{{"spans":[{}]}}]}}]}}"#,
            vec![r#"{"spanId":"01","name":"x"}"#; MAX_SPANS + 1].join(",")
        );
        assert!(parse(too_many.as_bytes()).is_err());
    }

    #[test]
    fn parser_rejects_missing_or_out_of_range_timestamps() {
        let missing =
            br#"{"resourceSpans":[{"scopeSpans":[{"spans":[{"spanId":"01","name":"call"}]}]}]}"#;
        assert!(parse(missing).is_err());
        let too_large = br#"{"resourceSpans":[{"scopeSpans":[{"spans":[{"spanId":"01","name":"call","startTimeUnixNano":"18446744073709551615","endTimeUnixNano":"18446744073709551615"}]}]}]}"#;
        assert!(parse(too_large).is_err());
    }

    proptest! {
        #[test]
        fn parser_never_panics_on_bounded_untrusted_json(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
            let _ = parse(&bytes);
        }
    }
}
