use std::path::Path;

/// `MAX_PATH` less the terminating NUL and the `\` that Windows appends to a directory.
const MAX_PLAIN_UNITS: usize = 258;

pub(super) fn without_verbatim_prefix(path: &Path) -> &Path {
    let Some(rest) = path.to_str().and_then(|text| text.strip_prefix(r"\\?\")) else {
        return path;
    };
    match rest.as_bytes() {
        [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic() => Path::new(rest),
        _ => path,
    }
}

pub(super) fn simplified(path: &Path) -> &Path {
    let plain = without_verbatim_prefix(path);
    let safe = plain.to_str().is_some_and(|text| {
        text.encode_utf16().count() <= MAX_PLAIN_UNITS
            && text
                .get(3..)
                .is_some_and(|rest| rest.is_empty() || rest.split('\\').all(is_plain_name))
    });
    if safe { plain } else { path }
}

/// Whether Win32 path normalization leaves this component as it is.
fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.contains(|character: char| {
            character.is_control()
                || matches!(character, '<' | '>' | ':' | '"' | '/' | '|' | '?' | '*')
        })
        && !is_device_name(name)
}

fn is_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default();
    let stem = stem.trim_end_matches(' ').to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    stem.strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|number| {
            matches!(
                number,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}
