use super::{Sink, lines_with_offsets, shell_word};
use rhumbly_core::Certainty::{Explicit, Inferred};
use std::{collections::BTreeSet, ops::Range};

mod workflow;
pub(super) use workflow::workflow;

pub(super) fn make(source: &str, sink: &mut Sink<'_>) {
    let mut continued = false;
    let mut definitions = 0usize;
    let mut emitted = BTreeSet::new();
    for (offset, line) in lines_with_offsets(source) {
        let skip = continued;
        continued = line
            .as_bytes()
            .iter()
            .rev()
            .take_while(|&&byte| byte == b'\\')
            .count()
            % 2
            != 0;
        if skip || line.starts_with('\t') {
            continue;
        }
        let head = line.split_whitespace().next();
        match head {
            Some("define") => {
                definitions += 1;
                continue;
            }
            Some("endef") => {
                definitions = definitions.saturating_sub(1);
                continue;
            }
            _ if definitions != 0 => continue,
            _ => {}
        }
        for (name, range) in make_names(line, offset) {
            if emitted.insert(name) {
                let kind = match name {
                    "build" | "all" => "build",
                    "test" | "check" => "test",
                    _ => "run",
                };
                sink.push(
                    name,
                    kind,
                    format!("make -- {}", shell_word(name)),
                    range,
                    Explicit,
                );
            }
        }
    }
}

fn make_names(line: &str, offset: usize) -> impl Iterator<Item = (&str, Range<usize>)> {
    let line = line.split('#').next().unwrap_or_default();
    let head = line
        .split_once(':')
        .filter(|(head, tail)| {
            !head.contains(['=', '$', ';'])
                && !tail.starts_with(['=', ':'])
                && !tail
                    .split(';')
                    .next()
                    .is_some_and(|rule| rule.contains('='))
        })
        .map_or("", |(head, _)| head);
    head.split_ascii_whitespace().filter_map(move |name| {
        let start = offset + (name.as_ptr() as usize - line.as_ptr() as usize);
        (!name.starts_with(['.', '-'])
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_.-/".contains(&byte)))
        .then_some((name, start..start + name.len()))
    })
}

pub(super) fn go(
    source: &str,
    packages: &mut BTreeSet<(String, &'static str)>,
    sink: &mut Sink<'_>,
) {
    let Some((package, range)) = go_package(source) else {
        return;
    };
    let is_test = sink.path.as_str().ends_with("_test.go");
    let (kind, command) = if is_test {
        ("test", "go test .")
    } else if package == "main" {
        ("run", "go run .")
    } else {
        return;
    };
    if packages.insert((sink.working_directory.to_owned(), kind)) {
        let name = if sink.working_directory == "." {
            package
        } else {
            sink.working_directory
                .rsplit('/')
                .next()
                .unwrap_or(sink.working_directory)
        };
        sink.push(name, kind, command.to_owned(), range, Inferred);
    }
}

fn go_package(source: &str) -> Option<(&str, Range<usize>)> {
    let remaining = go_trivia(source.strip_prefix('\u{feff}').unwrap_or(source))?;
    let after = remaining
        .strip_prefix("package")
        .filter(|tail| tail.starts_with(char::is_whitespace) || tail.starts_with("/*"))?;
    let tail = go_trivia(after)?;
    let length = tail
        .find(|ch: char| !(ch == '_' || ch.is_alphanumeric()))
        .unwrap_or(tail.len());
    let package = tail
        .get(..length)
        .filter(|name| name.starts_with(|ch: char| ch == '_' || ch.is_alphabetic()))?;
    let start = remaining.as_ptr() as usize - source.as_ptr() as usize;
    Some((
        package,
        start..(tail.as_ptr() as usize - source.as_ptr() as usize + length),
    ))
}

fn go_trivia(mut source: &str) -> Option<&str> {
    loop {
        source = source.trim_start();
        if let Some(comment) = source.strip_prefix("//") {
            source = comment.split_once('\n')?.1;
        } else if let Some(comment) = source.strip_prefix("/*") {
            source = comment.split_once("*/")?.1;
        } else {
            return Some(source);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn line_parsers_return_grounded_ranges(source in ".{0,2048}") {
            for (start, line) in lines_with_offsets(&source) {
                for (name, range) in make_names(line, start) {
                    prop_assert_eq!(source.get(range), Some(name));
                }
            }
            if let Some((name, range)) = go_package(&source) {
                prop_assert!(source.get(range).is_some_and(|value| value.ends_with(name)));
            }
        }
    }
}
