//! Derives the `Container.name` target shared by definition and call-site truth.
use crate::scip::symbol::{self, Descriptor, DescriptorKind, Symbol};

/// A target string and whether its symbol is callable.
pub(super) struct Target {
    pub(super) name: String,
    pub(super) method: bool,
}

/// Parses a global symbol into descriptors, rejecting locals and malformed symbols.
pub(super) fn descriptors(text: &str) -> Result<Vec<Descriptor<'_>>, &'static str> {
    match symbol::parse(text).map_err(|_| "invalid_symbol")? {
        Symbol::Global(descriptors) => Ok(descriptors),
        Symbol::Local(_) => Err("local"),
    }
}

pub(super) fn target(descriptors: &[Descriptor<'_>]) -> Result<Target, &'static str> {
    use DescriptorKind::*;
    let Some((last, preceding)) = descriptors.split_last() else {
        return Err("invalid_symbol");
    };
    if !matches!(last.kind, Type | Term | Method | Macro) {
        return Err("descriptor_kind");
    }
    if last.name == "impl" || !identifier(&last.name) {
        return Err("non_identifier");
    }
    let method = last.kind == Method;
    let Some(index) = preceding.iter().rposition(|part| part.kind == Type) else {
        return Ok(Target {
            name: last.name.to_string(),
            method,
        });
    };
    let container = &preceding[index].name;
    let container = if container == "impl" {
        let parameter = preceding[index + 1..]
            .iter()
            .find(|part| part.kind == TypeParameter)
            .ok_or("non_identifier")?;
        impl_self_type(&parameter.name)
    } else {
        container
    };
    if !identifier(container) {
        return Err("non_identifier");
    }
    Ok(Target {
        name: format!("{container}.{}", last.name),
        method,
    })
}

/// Reduces a rust-analyzer impl self type such as `&'a mut ser::Serializer<W, F>` to `Serializer`.
fn impl_self_type(name: &str) -> &str {
    let mut rest = name.trim();
    loop {
        let before = rest;
        rest = rest.trim_start_matches(['&', '*']).trim_start();
        if let Some(lifetime) = rest.strip_prefix('\'') {
            rest = lifetime
                .split_once(' ')
                .map_or("", |(_, tail)| tail.trim_start());
        }
        for keyword in ["mut ", "const ", "dyn "] {
            rest = rest.strip_prefix(keyword).unwrap_or(rest).trim_start();
        }
        if rest == before {
            break;
        }
    }
    // Slices, arrays, tuples and function pointers have no type name to qualify a member.
    if rest.starts_with(['[', '(']) || rest.starts_with("fn") && rest[2..].starts_with('(') {
        return "";
    }
    let base = rest.split('<').next().unwrap_or_default();
    base.rsplit("::").next().unwrap_or_default().trim()
}

fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || matches!(byte, b'_' | b'$'))
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$'))
}

#[cfg(test)]
mod tests {
    use super::impl_self_type;

    #[test]
    fn impl_self_types_reduce_to_the_type_name() {
        for (written, expected) in [
            ("Bytes", "Bytes"),
            ("Limit<T>", "Limit"),
            ("&'a mut Serializer<W, F>", "Serializer"),
            ("&mut value::Map<K, V>", "Map"),
            ("*const dyn Buf", "Buf"),
            ("&mut [core::mem::MaybeUninit<u8>]", ""),
            ("(A, B)", ""),
        ] {
            assert_eq!(impl_self_type(written), expected, "{written}");
        }
    }
}
