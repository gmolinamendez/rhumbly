use super::{Sink, lines_with_offsets};
use rhumbly_core::Certainty::Explicit;
use std::iter::Peekable;

pub(in crate::targets) fn workflow(source: &str, sink: &mut Sink<'_>) -> bool {
    let mut parser = Workflow::default();
    let mut lines = lines_with_offsets(source).peekable();
    while let Some((start, line)) = lines.next() {
        if !parser.line(start, line, &mut lines, sink) {
            return false;
        }
    }
    true
}

#[derive(Default)]
struct Workflow<'a> {
    jobs: bool,
    job_indent: Option<usize>,
    job: Option<&'a str>,
    job_field_indent: Option<usize>,
    steps: Option<usize>,
    step_indent: Option<usize>,
    fields_indent: Option<usize>,
}

impl<'a> Workflow<'a> {
    fn line(
        &mut self,
        start: usize,
        line: &'a str,
        lines: &mut Peekable<impl Iterator<Item = (usize, &'a str)>>,
        sink: &mut Sink<'_>,
    ) -> bool {
        let body = line.trim_start_matches(' ');
        let indent = line.len() - body.len();
        if body.is_empty() || body.starts_with('#') {
            return true;
        }
        if indent > 128 || body.starts_with('\t') {
            return false;
        }
        if indent == 0 {
            *self = Self {
                jobs: key(body, "jobs").is_some_and(empty_value),
                ..Self::default()
            };
        } else if self.jobs && self.job_indent.is_none_or(|depth| depth == indent) {
            self.job_line(body, indent, start, sink);
        } else if self.job.is_some() {
            self.step_line(body, indent, start, lines, sink);
        }
        true
    }

    fn job_line(&mut self, body: &'a str, indent: usize, start: usize, sink: &mut Sink<'_>) {
        self.job_indent = Some(indent);
        let job = body.split_once(':').and_then(|(name, value)| {
            (empty_value(value)
                && !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte)))
            .then_some(name)
        });
        self.job = job;
        self.job_field_indent = None;
        self.steps = None;
        if let Some(name) = job {
            sink.push(
                name,
                "ci_job",
                String::new(),
                start + indent..start + indent + name.len(),
                Explicit,
            );
        }
    }

    fn step_line(
        &mut self,
        body: &'a str,
        indent: usize,
        start: usize,
        lines: &mut Peekable<impl Iterator<Item = (usize, &'a str)>>,
        sink: &mut Sink<'_>,
    ) {
        let Some(job) = self.job else { return };
        let job_field = *self.job_field_indent.get_or_insert(indent);
        let Some(steps) = self.steps else {
            if indent == job_field && key(body, "steps").is_some_and(empty_value) {
                self.steps = Some(indent);
                self.step_indent = None;
                self.fields_indent = None;
            }
            return;
        };
        if indent < steps || (indent == steps && !body.starts_with("- ")) {
            self.steps = None;
            return;
        }
        let field = if let Some(step) = body.strip_prefix("- ")
            && self.step_indent.is_none_or(|depth| depth == indent)
        {
            self.step_indent = Some(indent);
            self.fields_indent = Some(indent + 2 + step.len() - step.trim_start().len());
            Some(step.trim_start())
        } else {
            (Some(indent) == self.fields_indent).then_some(body)
        };
        if let Some(value) = field.and_then(|field| key(field, "run")) {
            let (command, end) = run_value(
                value,
                self.fields_indent.unwrap_or(indent),
                start + indent + body.len(),
                lines,
            );
            // Step text can embed credentials in shapes no denylist covers, so only the
            // step's byte range is reported; callers read the source if they need it.
            if !command.is_empty() {
                sink.push(job, "ci_step", String::new(), start + indent..end, Explicit);
            }
        }
    }
}

fn key<'a>(body: &'a str, name: &str) -> Option<&'a str> {
    let (key, value) = body.split_once(':')?;
    (key.trim_end() == name && (value.is_empty() || value.starts_with(char::is_whitespace)))
        .then_some(value.trim_start())
}

fn empty_value(value: &str) -> bool {
    value.trim().is_empty() || value.trim_start().starts_with('#')
}

fn run_value<'a>(
    value: &str,
    indent: usize,
    mut end: usize,
    lines: &mut Peekable<impl Iterator<Item = (usize, &'a str)>>,
) -> (String, usize) {
    let mut result = value.to_owned();
    if value.is_empty() || matches!(value.as_bytes().first(), Some(b'|' | b'>')) {
        while let Some(&(start, line)) = lines.peek() {
            if !line.trim().is_empty() && line.len() - line.trim_start_matches(' ').len() <= indent
            {
                break;
            }
            lines.next();
            end = start + line.len();
            result.push('\n');
            result.push_str(line);
        }
    }
    (result, end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn workflow_ranges_remain_in_source(source in ".{0,4096}") {
            let Ok(path) = rhumbly_core::RelativePath::new(".github/workflows/test.yml") else { return Err(TestCaseError::fail("invalid test path")); };
            let mut report = crate::targets::TargetReport { revision: None, targets: vec![], truncated: false };
            let mut sink = Sink {
                report: &mut report, path: &path, working_directory: ".", hash: String::new(),
                output_bytes: &mut 0, format: crate::targets::Format::Workflow,
            };
            workflow(&source, &mut sink);
            for target in report.targets {
                prop_assert!(source.get(target.byte_range).is_some());
            }
        }
    }
}
