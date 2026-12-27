use super::{Output, OutputFormat, escaped};
use serde_json::Value;
use std::{fmt::Write as _, io::Write};

impl<W: Write> Output<W> {
    pub(crate) fn diff(&mut self, report: &Value, budget: usize) -> anyhow::Result<()> {
        let mut bytes = self.encode_diff(report)?;
        if bytes.len() >= budget && report["status"] == "available" {
            bytes = self.fit_diff(report, budget)?;
        }
        anyhow::ensure!(
            bytes.len() < budget,
            "diff byte budget cannot fit the report"
        );
        bytes.push(b'\n');
        self.write_encoded(&bytes)
    }

    fn encode_diff(&self, report: &Value) -> anyhow::Result<Vec<u8>> {
        match self.format {
            OutputFormat::Compact => Ok(compact(report).into_bytes()),
            OutputFormat::Json | OutputFormat::Jsonl => Ok(serde_json::to_vec(report)?),
        }
    }

    fn fit_diff(&self, report: &Value, budget: usize) -> anyhow::Result<Vec<u8>> {
        let collections = [
            ("symbols", "changed"),
            ("symbols", "added"),
            ("symbols", "removed"),
            ("edges", "added"),
            ("edges", "removed"),
        ];
        let mut packed = report.clone();
        packed["truncated"] = Value::Bool(true);
        for (section, field) in collections {
            packed[section][field] = Value::Array(Vec::new());
        }
        for (section, field) in collections {
            let Some(items) = report[section][field].as_array() else {
                continue;
            };
            let (mut low, mut high) = (0, items.len());
            while low < high {
                let count = low + (high - low).div_ceil(2);
                packed[section][field] = Value::Array(items[..count].to_vec());
                crate::diff::summarize_files(&mut packed);
                if self.encode_diff(&packed)?.len() < budget {
                    low = count;
                } else {
                    high = count - 1;
                }
            }
            packed[section][field] = Value::Array(items[..low].to_vec());
        }
        crate::diff::summarize_files(&mut packed);
        self.encode_diff(&packed)
    }
}

fn compact(report: &Value) -> String {
    let mut text = format!(
        "diff: generations {} → {} ({})",
        report["from_generation"].as_i64().unwrap_or_default(),
        report["to_generation"].as_i64().unwrap_or_default(),
        report["status"].as_str().unwrap_or("unknown")
    );
    for (category, key) in [
        ("added", "added"),
        ("removed", "removed"),
        ("changed", "changed"),
    ] {
        if let Some(items) = report["symbols"][key].as_array() {
            for item in items {
                let path = item["path"]
                    .as_str()
                    .or(item["after"]["path"].as_str())
                    .unwrap_or("");
                let name = item["name"]
                    .as_str()
                    .or(item["after"]["name"].as_str())
                    .unwrap_or("");
                let _ = write!(
                    text,
                    "\nsymbol {category} {} {}",
                    escaped(name),
                    escaped(path)
                );
            }
        }
    }
    if report["truncated"] == true {
        text.push_str("\ntruncated");
    }
    text
}
