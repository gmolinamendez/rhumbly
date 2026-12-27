//! SCIP symbol grammar, including escaped header fields and descriptor names.
use std::borrow::Cow;
use thiserror::Error;

/// The input string is not a valid SCIP symbol.
#[derive(Debug, Error, Eq, PartialEq)]
#[error("invalid SCIP symbol")]
pub struct SymbolError;

/// Parsed SCIP symbol.
#[derive(Debug, Eq, PartialEq)]
pub enum Symbol<'a> {
    /// Document-local identifier (`local <id>`).
    Local(&'a str),
    /// Global symbol with its sequence of descriptors.
    Global(Vec<Descriptor<'a>>),
}

/// One descriptor segment within a global SCIP symbol.
#[derive(Debug, Eq, PartialEq)]
pub struct Descriptor<'a> {
    /// Unescaped descriptor name.
    pub name: Cow<'a, str>,
    /// Descriptor suffix kind.
    pub kind: DescriptorKind,
}

/// Descriptor kind in the SCIP symbol grammar.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DescriptorKind {
    /// Namespace/module (`/`).
    Namespace,
    /// Type (`#`).
    Type,
    /// Value/field/constant (`.`).
    Term,
    /// Method/function (`(...)`).
    Method,
    /// Type parameter (`[...]`).
    TypeParameter,
    /// Parameter (`(...)`).
    Parameter,
    /// Metadata (`:`).
    Meta,
    /// Macro (`!`).
    Macro,
}

/// Parses a local or global symbol and returns its descriptors in source order.
pub fn parse(mut text: &str) -> Result<Symbol<'_>, SymbolError> {
    if let Some(id) = text.strip_prefix("local ") {
        if !id.is_empty() && id.bytes().all(simple) {
            return Ok(Symbol::Local(id));
        }
        return Err(SymbolError);
    }
    for _ in 0..4 {
        text = header(text)?;
    }
    let mut descriptors = Vec::new();
    while !text.is_empty() {
        let (descriptor, rest) = descriptor(text)?;
        descriptors.push(descriptor);
        text = rest;
    }
    if descriptors.is_empty() {
        return Err(SymbolError);
    }
    Ok(Symbol::Global(descriptors))
}

fn header(mut text: &str) -> Result<&str, SymbolError> {
    let mut has_escape = false;
    loop {
        let (value, tail) = text.split_once(' ').ok_or(SymbolError)?;
        if let Some(escaped) = tail.strip_prefix(' ') {
            has_escape = true;
            text = escaped;
        } else if !value.is_empty() || has_escape {
            return Ok(tail);
        } else {
            return Err(SymbolError);
        }
    }
}

fn descriptor(text: &str) -> Result<(Descriptor<'_>, &str), SymbolError> {
    use DescriptorKind::*;
    let (name, kind, rest) = if let Some(inner) = text.strip_prefix('[') {
        let (name, tail) = name(inner)?;
        (
            name,
            TypeParameter,
            tail.strip_prefix(']').ok_or(SymbolError)?,
        )
    } else if let Some(inner) = text.strip_prefix('(') {
        let (name, tail) = name(inner)?;
        (name, Parameter, tail.strip_prefix(')').ok_or(SymbolError)?)
    } else {
        let (name, tail) = name(text)?;
        let (kind, rest) = match tail.as_bytes() {
            [b'/', ..] => (Namespace, &tail[1..]),
            [b'#', ..] => (Type, &tail[1..]),
            [b'.', ..] => (Term, &tail[1..]),
            [b':', ..] => (Meta, &tail[1..]),
            [b'!', ..] => (Macro, &tail[1..]),
            [b'(', ..] => {
                let inner = &tail[1..];
                let tail = if inner.starts_with(')') {
                    inner
                } else {
                    self::name(inner)?.1
                };
                (Method, tail.strip_prefix(").").ok_or(SymbolError)?)
            }
            _ => return Err(SymbolError),
        };
        (name, kind, rest)
    };
    Ok((Descriptor { name, kind }, rest))
}

fn name(text: &str) -> Result<(Cow<'_, str>, &str), SymbolError> {
    if let Some(mut inner) = text.strip_prefix('`') {
        let mut escaped = String::new();
        loop {
            let (part, tail) = inner.split_once('`').ok_or(SymbolError)?;
            if let Some(rest) = tail.strip_prefix('`') {
                escaped.push_str(part);
                escaped.push('`');
                inner = rest;
            } else if escaped.is_empty() {
                return (!part.is_empty())
                    .then_some((Cow::Borrowed(part), tail))
                    .ok_or(SymbolError);
            } else {
                escaped.push_str(part);
                return Ok((Cow::Owned(escaped), tail));
            }
        }
    }
    let length = text.bytes().take_while(|byte| simple(*byte)).count();
    if length == 0 {
        return Err(SymbolError);
    }
    Ok((Cow::Borrowed(&text[..length]), &text[length..]))
}

fn simple(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'+' | b'-' | b'$')
}
