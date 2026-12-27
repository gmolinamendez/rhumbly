pub(super) use super::tokens::Language;
use super::{
    Collector, KnowledgeKind as Kind,
    tokens::{Token, Tokens},
};

pub(super) fn extract(source: &str, language: Language, out: &mut Collector<'_>) {
    out.extractor = match language {
        Language::Graphql => "rhumbly.knowledge.graphql/1",
        Language::Protobuf => "rhumbly.knowledge.protobuf/1",
        Language::Sql => "rhumbly.knowledge.sql/1",
    };
    let mut tokens = Tokens::new(source, language).peekable();
    let mut depth = 0usize;
    let mut boundary = true;
    while let Some(token) = tokens.next() {
        if out.expired() {
            break;
        }
        match token.text {
            "{" | "(" | "[" => depth += 1,
            "}" | ")" | "]" => depth = depth.saturating_sub(1),
            _ => {}
        }
        let allowed = out.depth_allowed(depth);
        if allowed {
            match language {
                Language::Graphql if depth == 0 => graphql(&token, &mut tokens, out),
                Language::Protobuf if boundary => protobuf(&token, &mut tokens, out),
                Language::Sql if depth == 0 && token.text.eq_ignore_ascii_case("create") => {
                    sql(&mut tokens, out)
                }
                _ => {}
            }
        }
        if language == Language::Protobuf {
            boundary = matches!(token.text, ";" | "{" | "}");
        }
    }
}

type Stream<'a> = std::iter::Peekable<Tokens<'a>>;

fn graphql(token: &Token<'_>, tokens: &mut Stream<'_>, out: &mut Collector<'_>) {
    let kind = match token.text {
        "type" | "interface" | "input" | "enum" | "union" | "scalar" => Kind::GraphqlType,
        "query" | "mutation" | "subscription" => Kind::GraphqlOperation,
        "@" => {
            tokens.next_if(|next| next.identifier);
            return;
        }
        "fragment" => {
            tokens.next_if(|next| next.identifier);
            if take(tokens, "on") {
                tokens.next_if(|next| next.identifier);
            }
            return;
        }
        _ => return,
    };
    if let Some(name) = tokens.next_if(|next| next.identifier) {
        out.emit(kind, name.text, name.range);
        if token.text == "union" && take(tokens, "=") {
            take(tokens, "|");
            while !out.expired() && tokens.next_if(|next| next.identifier).is_some() {
                if !take(tokens, "|") {
                    break;
                }
            }
        }
    } else if kind == Kind::GraphqlOperation
        && tokens
            .peek()
            .is_some_and(|next| matches!(next.text, "{" | "(" | "@"))
    {
        out.emit(kind, token.text, token.range.clone());
    }
}

fn protobuf(token: &Token<'_>, tokens: &mut Stream<'_>, out: &mut Collector<'_>) {
    let kind = match token.text {
        "package" => Kind::Package,
        "message" => Kind::Message,
        "enum" => Kind::Enum,
        "service" => Kind::Service,
        "rpc" => Kind::Rpc,
        _ => return,
    };
    if let Some((name, range)) = name(tokens, kind == Kind::Package, out) {
        out.emit(kind, &name, range);
    }
}

fn take(tokens: &mut Stream<'_>, word: &str) -> bool {
    tokens
        .next_if(|token| token.text.eq_ignore_ascii_case(word))
        .is_some()
}

fn sql(tokens: &mut Stream<'_>, out: &mut Collector<'_>) {
    if take(tokens, "or") && !take(tokens, "replace") {
        return;
    }
    if !take(tokens, "temp") {
        take(tokens, "temporary");
    }
    take(tokens, "unique");
    let kind = if take(tokens, "table") {
        Kind::Table
    } else if take(tokens, "view") {
        Kind::View
    } else if take(tokens, "materialized") && take(tokens, "view") {
        Kind::MaterializedView
    } else if take(tokens, "index") {
        Kind::Index
    } else {
        return;
    };
    take(tokens, "concurrently");
    if take(tokens, "if") && !(take(tokens, "not") && take(tokens, "exists")) {
        return;
    }
    if let Some((name, range)) = name(tokens, true, out) {
        out.emit(kind, &name, range);
    }
}

fn name(
    tokens: &mut Stream<'_>,
    qualified: bool,
    out: &mut Collector<'_>,
) -> Option<(String, std::ops::Range<usize>)> {
    let first = tokens.next_if(|token| token.identifier)?;
    let mut name = first.text.to_owned();
    let mut range = first.range;
    while qualified && take(tokens, ".") {
        if out.expired() || name.len() > 1024 {
            out.result.partial = true;
            return None;
        }
        let part = tokens.next_if(|token| token.identifier)?;
        name.push('.');
        name.push_str(part.text);
        range.end = part.range.end;
    }
    Some((name, range))
}
