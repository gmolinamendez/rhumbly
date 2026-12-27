//! Parsers for repository configuration files (`tsconfig.json`, `jsconfig.json`, `package.json`).

use super::{
    PackageManifest, TsConfig,
    jsonc::{Value, parse},
};
use std::rc::Rc;

/// Parses `tsconfig.json` / `jsconfig.json` (JSON with `//`, `/* */` comments and trailing commas).
pub fn parse_tsconfig(bytes: &[u8]) -> Option<TsConfig> {
    let Value::Object(entries) = parse(bytes, true)? else {
        return None;
    };
    let mut config = TsConfig::default();
    for (key, val) in entries {
        match key.as_str() {
            "extends" => {
                if let Value::String(s) = val {
                    config.extends = Some(s);
                }
            }
            "compilerOptions" => match val {
                Value::Null => {}
                Value::Object(opts) => parse_compiler_options(opts, &mut config)?,
                _ => return None,
            },
            _ => {}
        }
    }
    Some(config)
}

fn parse_compiler_options(opts: Vec<(String, Value)>, config: &mut TsConfig) -> Option<()> {
    for (key, val) in opts {
        match key.as_str() {
            "baseUrl" => match val {
                Value::Null => {}
                Value::String(s) => config.base_url = Some(s),
                _ => return None,
            },
            "paths" => match val {
                Value::Null => {}
                Value::Object(entries) => config.paths = Some(Rc::new(parse_paths(entries)?)),
                _ => return None,
            },
            _ => {}
        }
    }
    Some(())
}

/// Each import can try every target, so a table far beyond real projects is refused.
const MAX_PATH_PATTERNS: usize = 1_000;
const MAX_PATH_TARGETS: usize = 16;

fn parse_paths(entries: Vec<(String, Value)>) -> Option<Vec<(String, Vec<String>)>> {
    if entries.len() > MAX_PATH_PATTERNS {
        return None;
    }
    let mut out = Vec::with_capacity(entries.len());
    for (pattern, val) in entries {
        let Value::Array(items) = val else {
            return None;
        };
        if items.len() > MAX_PATH_TARGETS {
            return None;
        }
        let mut targets = Vec::with_capacity(items.len());
        for item in items {
            let Value::String(target) = item else {
                return None;
            };
            targets.push(target);
        }
        out.push((pattern, targets));
    }
    Some(out)
}

/// Parses a repository `package.json` into `(name, PackageManifest)`.
pub fn parse_package_json(dir: &str, bytes: &[u8]) -> Option<(String, PackageManifest)> {
    let Value::Object(entries) = parse(bytes, false)? else {
        return None;
    };
    let mut name: Option<String> = None;
    let mut source = None;
    let mut types = None;
    let mut module = None;
    let mut main = None;
    for (key, val) in entries {
        let Value::String(s) = val else {
            continue;
        };
        if s.is_empty() {
            continue;
        }
        match key.as_str() {
            "name" => name = Some(s),
            "source" => source = Some(s),
            "types" => types = Some(s),
            "module" => module = Some(s),
            "main" => main = Some(s),
            _ => {}
        }
    }
    Some((
        name?,
        PackageManifest {
            dir: dir.to_owned(),
            source,
            types,
            module,
            main,
        },
    ))
}

/// Parses the `module` directive of a `go.mod` file. Ignores `replace`, `require`, etc.
pub fn parse_go_mod(bytes: &[u8]) -> Option<String> {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let text = std::str::from_utf8(bytes).ok()?;
    let mut found: Option<String> = None;
    for raw_line in text.lines() {
        let line = strip_go_comment(raw_line).trim();
        let Some(rest) = line.strip_prefix("module") else {
            continue;
        };
        if !rest.starts_with([' ', '\t']) {
            continue;
        }
        let arg = rest.trim();
        let path = unquote_go_mod_path(arg)?;
        if !valid_go_module_path(path) || found.replace(path.to_owned()).is_some() {
            return None;
        }
    }
    found
}

fn strip_go_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(b'"') if b == b'\\' => i += 1,
            Some(_) => {}
            None if matches!(b, b'"' | b'`') => quote = Some(b),
            None if b == b'/' && bytes.get(i + 1) == Some(&b'/') => return &line[..i],
            None => {}
        }
        i += 1;
    }
    line
}

fn unquote_go_mod_path(arg: &str) -> Option<&str> {
    if let Some(rest) = arg.strip_prefix('"') {
        let (path, tail) = rest.split_once('"')?;
        return tail.trim().is_empty().then_some(path);
    }
    if let Some(rest) = arg.strip_prefix('`') {
        let (path, tail) = rest.split_once('`')?;
        return tail.trim().is_empty().then_some(path);
    }
    (!arg.is_empty() && !arg.contains(char::is_whitespace)).then_some(arg)
}

fn valid_go_module_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 1024
        && !path.starts_with('/')
        && !path.ends_with('/')
        && !path.contains(['\0', '\\'])
        && !path.chars().any(|c| c.is_control() || c.is_whitespace())
        && path
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

#[cfg(test)]
mod tests {
    use super::{MAX_PATH_PATTERNS, MAX_PATH_TARGETS, parse_tsconfig};

    fn with_paths(patterns: usize, targets: usize) -> bool {
        let list = vec!["\"a\""; targets].join(",");
        let entries: Vec<_> = (0..patterns)
            .map(|n| format!("\"p{n}\":[{list}]"))
            .collect();
        let text = format!(
            "{{\"compilerOptions\":{{\"paths\":{{{}}}}}}}",
            entries.join(",")
        );
        parse_tsconfig(text.as_bytes()).is_some()
    }

    #[test]
    fn a_path_table_beyond_the_limits_is_refused() {
        assert!(with_paths(MAX_PATH_PATTERNS, 1));
        assert!(with_paths(1, MAX_PATH_TARGETS));
        assert!(!with_paths(MAX_PATH_PATTERNS + 1, 1));
        assert!(!with_paths(1, MAX_PATH_TARGETS + 1));
    }
}
