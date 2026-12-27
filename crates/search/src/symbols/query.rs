use super::SymbolRequest;
use crate::{MAX_PATTERN_BYTES, SearchError};
use rhumbly_core::{ByteRange, RelativePath, SymbolKind, language_for_path};
use rhumbly_store::SymbolCandidate;
use std::cmp::Reverse;

pub(crate) struct QualifiedQuery {
    text: String,
    name_start: usize,
}

impl QualifiedQuery {
    pub(crate) fn parse(query: &str) -> Result<Self, SearchError> {
        if query.len() > MAX_PATTERN_BYTES {
            return Err(SearchError::PatternTooLong);
        }
        let mut text = query.replace("::", ".").replace('\\', ".");
        let name_start = text.rfind('.').map_or(0, |offset| offset + 1);
        // A PHP property is declared and queried as `$name`; its symbol name has no sigil.
        if text[name_start..].starts_with('$') {
            text.remove(name_start);
        }
        if text.contains('\0') || text.split('.').any(str::is_empty) {
            return Err(SearchError::InvalidSymbolQuery);
        }
        Ok(Self { text, name_start })
    }

    pub(crate) fn name(&self) -> &str {
        &self.text[self.name_start..]
    }

    fn qualified(&self) -> bool {
        self.name_start > 0
    }

    pub(crate) fn matches(&self, candidate: &SymbolCandidate, ignore_case: bool) -> bool {
        if self.name_start == 0 {
            return true;
        }
        let prefix = &self.text[..self.name_start - 1];
        let Some(container) = candidate.container.as_deref() else {
            return false;
        };
        let mut scopes = container.rsplit('.');
        prefix.rsplit('.').all(|part| {
            scopes.next().is_some_and(|scope| {
                scope == part || (ignore_case && scope.eq_ignore_ascii_case(part))
            })
        })
    }
}

pub(crate) fn ranked(
    mut candidates: Vec<SymbolCandidate>,
    request: &SymbolRequest,
    name: &QualifiedQuery,
) -> Vec<SymbolCandidate> {
    candidates.retain(|candidate| {
        name.matches(candidate, request.ignore_case)
            && request
                .language
                .is_none_or(|language| language.as_str() == candidate.language)
            && language_for_path(&candidate.path)
                .is_some_and(|language| language.as_str() == candidate.language)
    });
    candidates.sort_by(|a, b| rank(a, name).cmp(&rank(b, name)));
    candidates
}

pub(crate) fn rank<'a>(
    candidate: &'a SymbolCandidate,
    query: &QualifiedQuery,
) -> (
    Reverse<bool>,
    bool,
    bool,
    &'a RelativePath,
    Option<u64>,
    Option<u64>,
) {
    let type_like = matches!(
        candidate.kind,
        SymbolKind::Module
            | SymbolKind::Namespace
            | SymbolKind::Class
            | SymbolKind::Struct
            | SymbolKind::Record
            | SymbolKind::Interface
            | SymbolKind::Trait
            | SymbolKind::Enum
            | SymbolKind::Union
            | SymbolKind::Impl
            | SymbolKind::TypeAlias
            | SymbolKind::Delegate
    );
    // An unqualified name asks for a declaration with that name, not a member of a type.
    let member = matches!(
        candidate.kind,
        SymbolKind::Method
            | SymbolKind::Constructor
            | SymbolKind::Property
            | SymbolKind::Field
            | SymbolKind::Event
    );
    (
        Reverse(candidate.name == query.name()),
        !type_like,
        member && !query.qualified(),
        &candidate.path,
        candidate.range.map(ByteRange::start),
        candidate.name_range.map(ByteRange::start),
    )
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::{QualifiedQuery, rank};
    use rhumbly_core::{ContentHash, RelativePath, SymbolKind};
    use rhumbly_store::SymbolCandidate;

    fn candidate(kind: SymbolKind, path: &str, container: Option<&str>) -> SymbolCandidate {
        SymbolCandidate {
            path: RelativePath::new(path).expect("relative path"),
            file_hash: ContentHash::new([0; 32]),
            kind,
            name: "str_contains".into(),
            container: container.map(str::to_owned),
            range: None,
            name_range: None,
            extractor: "test".into(),
            language: "php".into(),
        }
    }

    #[test]
    fn a_php_property_sigil_is_not_part_of_the_symbol_name() {
        let query = QualifiedQuery::parse("Monolog\\LogRecord::$extra").expect("valid query");
        assert_eq!(query.name(), "extra");
        assert!(query.matches(
            &SymbolCandidate {
                container: Some("Monolog.LogRecord".into()),
                ..candidate(SymbolKind::Property, "LogRecord.php", None)
            },
            false
        ));
        assert!(QualifiedQuery::parse("Record.$").is_err());
    }

    #[test]
    fn an_unqualified_name_prefers_a_free_declaration_over_a_type_member() {
        let method = candidate(SymbolKind::Method, "Php80.php", Some("Php80"));
        let function = candidate(SymbolKind::Function, "bootstrap.php", None);
        let bare = QualifiedQuery::parse("str_contains").expect("valid query");
        assert!(rank(&function, &bare) < rank(&method, &bare));
        let qualified = QualifiedQuery::parse("Php80.str_contains").expect("valid query");
        assert!(rank(&method, &qualified) < rank(&function, &qualified));
    }
}
