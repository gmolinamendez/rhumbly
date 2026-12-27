use super::{AppCategory, Emitter, explicit};
use std::ops::Range;

pub(super) fn scan(source: &str, output: &mut Emitter) {
    if output.max_depth == 0 {
        output.truncate();
        return;
    }
    let mut offset = 0;
    let mut continued = false;
    let mut escape = '\\';
    for line in source.split_inclusive('\n') {
        if !output.running() {
            break;
        }
        let start = offset + line.len() - line.trim_start().len();
        offset += line.len();
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            if line.eq_ignore_ascii_case("# escape=`") {
                escape = '`';
            }
            continue;
        }
        // Heredoc bodies can contain arbitrary Dockerfile-looking text.
        if line.contains("<<") {
            output.truncate();
            break;
        }
        let continuation = line.ends_with(escape);
        if !continued && !continuation {
            instruction(line, start..start + line.len(), output);
        } else {
            output.truncate();
        }
        continued = continuation;
    }
}

fn instruction(line: &str, range: Range<usize>, output: &mut Emitter) {
    let Some((opcode, argument)) = line.split_once(char::is_whitespace) else {
        return;
    };
    let mut words = argument.split_whitespace();
    if opcode.eq_ignore_ascii_case("FROM") {
        if let Some(image) = words
            .find(|word| !word.starts_with("--"))
            .filter(|word| image(word))
        {
            explicit(output, range, AppCategory::ContainerImage, image, None);
        }
    } else if opcode.eq_ignore_ascii_case("EXPOSE") {
        for item in words
            .take_while(|word| !word.starts_with('#'))
            .filter(|word| port(word))
        {
            if !output.running() {
                break;
            }
            explicit(output, range.clone(), AppCategory::Port, item, None);
        }
    } else if (opcode.eq_ignore_ascii_case("ENTRYPOINT") || opcode.eq_ignore_ascii_case("CMD"))
        && let Some(executable) = executable(argument)
    {
        // The declaration range identifies the opcode without quoting command arguments.
        let end = range.start + opcode.len();
        explicit(
            output,
            range.start..end,
            AppCategory::Service,
            &opcode.to_ascii_uppercase(),
            Some(executable),
        );
    }
}

fn executable(argument: &str) -> Option<&str> {
    let argument = argument.trim_start();
    let executable = if let Some(array) = argument.strip_prefix('[') {
        array.trim_start().strip_prefix('"')?.split_once('"')?.0
    } else {
        argument.split_whitespace().next()?
    };
    (!executable.is_empty()
        && executable
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._-".contains(&byte)))
    .then_some(executable)
}

pub(super) fn image(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._-@:+".contains(&byte))
}

pub(super) fn port(value: &str) -> bool {
    let (address, protocol) = value.split_once('/').unwrap_or((value, "tcp"));
    matches!(protocol, "tcp" | "udp" | "sctp")
        && address.rsplit(':').next().is_some_and(|last| {
            let (first, last) = last.split_once('-').unwrap_or((last, last));
            matches!((first.parse::<u16>(), last.parse::<u16>()), (Ok(first), Ok(last)) if first > 0 && first <= last)
        })
        && address.bytes().all(|byte| byte.is_ascii_hexdigit() || b".:-[]".contains(&byte))
}
