//! The encoded receiver path of a call and the type names that member values may carry.
//!
//! One grammar serves the extractor, the write-path validator and the resolver:
//! `head(.member)*`, where `head` is a type name, `@type:Name`, `@scoped:Name` or `@isa:Name`, and a member is a name
//! optionally followed by `()` and the C# await marker `~`. C# type names may carry their generic arity as a CLR-style suffix
//! `` `N ``, shared by every type-name hint (see [`split_arity`]). A PHP hint may start with the
//! global-namespace marker `\` (see [`split_global`]).
//!
//! The PHP head `@unknown` takes no members.

/// Most members a path may carry after its head.
pub const MAX_PATH_MEMBERS: usize = 4;

/// Largest generic arity a type-name suffix may carry.
pub const MAX_TYPE_ARITY: u8 = 63;

/// Leading character of a PHP type hint spelled fully qualified in the global namespace.
pub const GLOBAL_MARKER: char = '\\';

/// Longest component of a path, in characters.
const MAX_COMPONENT_CHARS: usize = 128;

/// Longest full name of a PHP class, in bytes.
const MAX_CLASS_BYTES: usize = 1024;

const STATIC_PREFIX: &str = "@type:";
const SCOPED_PREFIX: &str = "@scoped:";
const INSTANCE_PREFIX: &str = "@isa:";
const UNKNOWN: &str = "@unknown";

/// Type names that carry no usable member value type.
const SENTINEL_TYPES: &[&str] = &[
    "void",
    "var",
    "dynamic",
    "mixed",
    "object",
    "self",
    "static",
    "parent",
    "never",
    "null",
    "array",
    "callable",
    "iterable",
    "Task",
    "ValueTask",
    "IEnumerable",
    "IAsyncEnumerable",
];

/// The start of a receiver path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PathHead<'a> {
    /// A type name the extractor resolved from declarations in the same file.
    Type(&'a str),
    /// An identifier written like a type that no local, parameter or member binds. It may be a
    /// type, or a property the scan could not see.
    Static(&'a str),
    /// A static spelling that requires checking the enclosing type hierarchies for a binding.
    Scoped(&'a str),
    /// A PHP `instanceof` check. A definer on this type narrows the call. No definer leaves
    /// the name matches, because the value may be a subclass.
    Instance(&'a str),
    /// PHP picks the class at run time, or outside code returns the receiver. The method name
    /// alone is no evidence of a target.
    Unknown,
}

impl<'a> PathHead<'a> {
    /// The type name, with its global-namespace marker and arity suffix when it has them. Empty
    /// when the type is unknown.
    pub fn name(self) -> &'a str {
        match self {
            Self::Type(name) | Self::Static(name) | Self::Scoped(name) | Self::Instance(name) => {
                name
            }
            Self::Unknown => "",
        }
    }
}

/// One member access of a receiver path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PathMember<'a> {
    /// Member name.
    pub name: &'a str,
    /// The member is written as a call, `name()`.
    pub call: bool,
    /// C# awaits this member value before using its result.
    pub awaited: bool,
}

/// A decoded receiver path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReceiverPath<'a> {
    /// Where the path starts.
    pub head: PathHead<'a>,
    /// Generic arity written on the head, when known.
    pub head_arity: Option<u8>,
    /// Member accesses in source order, at most [`MAX_PATH_MEMBERS`].
    pub members: Vec<PathMember<'a>>,
}

impl<'a> ReceiverPath<'a> {
    /// Decodes a stored path, or None when it violates the grammar.
    pub fn parse(text: &'a str) -> Option<Self> {
        if text == UNKNOWN {
            return Some(Self {
                head: PathHead::Unknown,
                head_arity: None,
                members: Vec::new(),
            });
        }
        let mut parts = text.split('.');
        let head = parts.next()?;
        let (head, head_arity) = if let Some(name) = head.strip_prefix(STATIC_PREFIX) {
            let (name, arity) = head_component(name)?;
            (PathHead::Static(name), arity)
        } else if let Some(name) = head.strip_prefix(SCOPED_PREFIX) {
            let (name, arity) = head_component(name)?;
            (PathHead::Scoped(name), arity)
        } else if let Some(name) = head.strip_prefix(INSTANCE_PREFIX) {
            let (name, arity) = head_component(name)?;
            (PathHead::Instance(name), arity)
        } else {
            let (name, arity) = head_component(head)?;
            (PathHead::Type(name), arity)
        };
        let mut members = Vec::new();
        for part in parts {
            let (part, awaited) = part
                .strip_suffix('~')
                .map_or((part, false), |name| (name, true));
            let (name, call) = part
                .strip_suffix("()")
                .map_or((part, false), |name| (name, true));
            if members.len() == MAX_PATH_MEMBERS {
                return None;
            }
            members.push(PathMember {
                name: member_component(name)?,
                call,
                awaited,
            });
        }
        Some(Self {
            head,
            head_arity,
            members,
        })
    }

    /// Encodes a path, or None when a component would not decode.
    pub fn encode(
        head: PathHead<'_>,
        head_arity: Option<u8>,
        members: &[PathMember<'_>],
    ) -> Option<String> {
        if members.len() > MAX_PATH_MEMBERS
            || head_arity.is_some_and(|arity| arity > MAX_TYPE_ARITY)
        {
            return None;
        }
        if head == PathHead::Unknown {
            return (members.is_empty() && head_arity.is_none()).then(|| UNKNOWN.to_owned());
        }
        let name = with_arity(head.name(), head_arity);
        head_component(&name)?;
        let mut text = match head {
            PathHead::Type(_) => name,
            PathHead::Static(_) => format!("{STATIC_PREFIX}{name}"),
            PathHead::Scoped(_) => format!("{SCOPED_PREFIX}{name}"),
            PathHead::Instance(_) => format!("{INSTANCE_PREFIX}{name}"),
            PathHead::Unknown => return None,
        };
        for member in members {
            member_component(member.name)?;
            text.push('.');
            text.push_str(member.name);
            if member.call {
                text.push_str("()");
            }
            if member.awaited {
                text.push('~');
            }
        }
        Some(text)
    }
}

/// Whether a text is the full name of a PHP class: plain segments joined by `\`, with no leading
/// one.
pub fn valid_class_name(name: &str) -> bool {
    name.len() <= MAX_CLASS_BYTES
        && name
            .split(GLOBAL_MARKER)
            .all(|segment| member_component(segment).is_some())
}

fn component(text: &str) -> Option<&str> {
    (!text.is_empty()
        && text.chars().count() <= MAX_COMPONENT_CHARS
        && !text.chars().any(|character| {
            character.is_control()
                || character.is_whitespace()
                || matches!(character, '.' | '(' | ')' | ':' | '@')
        }))
    .then_some(text)
}

fn head_component(text: &str) -> Option<(&str, Option<u8>)> {
    if !valid_type_hint(text) {
        return None;
    }
    let (marked, arity) = split_arity(text);
    Some((component(marked)?, arity))
}

/// Path members are plain names; a generic arity suffix belongs to type names only.
fn member_component(text: &str) -> Option<&str> {
    component(text).filter(|text| !text.contains(['`', '~']))
}

/// Splits the generic arity suffix `` `N `` from a type-name hint.
///
/// A valid suffix is exactly one trailing `` `digits `` with no leading zero, a value of at most
/// [`MAX_TYPE_ARITY`] and a non-empty base that holds no other backtick. A hint without one has
/// an unknown arity. A malformed suffix is stripped, which also makes the arity unknown: the
/// result is the text before its first backtick, which is empty when the hint is a bare backtick.
pub fn split_arity(text: &str) -> (&str, Option<u8>) {
    let Some(first) = text.find('`') else {
        return (text, None);
    };
    if let Some(last) = text.rfind('`').filter(|&last| last == first && first > 0) {
        let digits = &text[last + 1..];
        let canonical = !digits.is_empty()
            && digits.bytes().all(|byte| byte.is_ascii_digit())
            && (digits == "0" || !digits.starts_with('0'));
        if canonical
            && let Ok(arity) = digits.parse::<u8>()
            && arity <= MAX_TYPE_ARITY
        {
            return (&text[..first], Some(arity));
        }
    }
    (&text[..first], None)
}

/// Splits the global-namespace marker `\` from a type-name hint.
///
/// A valid marker is exactly one leading `\` followed by a non-empty name with no other `\`: the
/// hint names a type declared in the global namespace. A hint with a malformed marker (`\A\B`,
/// `A\B`, a bare `\`) is stripped to the text after its last `\`, which makes it an ordinary
/// short-name hint, or an empty one for a bare `\`.
pub fn split_global(text: &str) -> (&str, bool) {
    match text.strip_prefix(GLOBAL_MARKER) {
        Some(name) if !name.is_empty() && !name.contains(GLOBAL_MARKER) => (name, true),
        _ => (text.rsplit(GLOBAL_MARKER).next().unwrap_or(text), false),
    }
}

/// Writes a type name with its global-namespace marker when `global` is set.
pub fn with_global(name: &str, global: bool) -> String {
    if global {
        format!("{GLOBAL_MARKER}{name}")
    } else {
        name.to_owned()
    }
}

/// Writes a type name with its generic arity suffix, or the bare name when the arity is unknown
/// or out of range.
pub fn with_arity(name: &str, arity: Option<u8>) -> String {
    match arity.filter(|&arity| arity <= MAX_TYPE_ARITY) {
        Some(arity) => format!("{name}`{arity}"),
        None => name.to_owned(),
    }
}

/// Whether a type-name hint is a non-empty name with no backtick, or with exactly one valid
/// arity suffix, optionally after one valid global-namespace marker. Length and character limits
/// belong to the caller.
pub fn valid_type_hint(text: &str) -> bool {
    let (name, global) = split_global(text);
    if !global && name.len() != text.len() {
        return false;
    }
    let (base, arity) = split_arity(name);
    !base.is_empty() && (arity.is_some() || base.len() == name.len())
}

/// Whether a normalized type name may be recorded as the value type of a member.
///
/// Accepts an optional arity suffix, then rejects names whose bare form is not a single plain type
/// name (generics, qualifiers, nullable, reference, union, array and call punctuation) and the
/// sentinel names above, with or without a suffix.
pub fn valid_value_type(name: &str) -> bool {
    if !valid_type_hint(name) {
        return false;
    }
    let (base, _) = split_arity(split_global(name).0);
    let mut characters = base.chars();
    characters
        .next()
        .is_some_and(|first| first == '_' || first.is_alphabetic())
        && name.chars().count() <= 1024
        && characters.all(|character| character == '_' || character.is_alphanumeric())
        && !SENTINEL_TYPES
            .iter()
            .any(|sentinel| sentinel.eq_ignore_ascii_case(base))
}

/// The payload of a C# task-valued member, when the stored type has that form.
pub fn awaited_value_type(name: &str) -> Option<&str> {
    name.strip_prefix("@await:")
        .filter(|name| valid_value_type(name))
}
