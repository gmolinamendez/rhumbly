use crate::{
    AdapterError, ExtractLimits,
    calls::{PlainScopes, ReceiverTypes, method_values::DeclaredMethods},
    grammar, names,
};
use rhumbly_core::{
    ExtractedSymbol, Extraction, ExtractionStatus, Language, SymbolKind, rust_impl_name,
};
use std::{borrow::Cow, mem::size_of, time::Instant};
use tree_sitter::{Node, Tree, TreeCursor};

pub(crate) mod go;
mod hierarchy;
mod references;
mod rust_macros;
pub(crate) mod script;
mod value_types;

const MAX_RETAINED_BYTES: usize = 32 * 1024 * 1024;
const MAX_SYMBOLS: usize = 1_048_576;

#[derive(Clone, Copy, Default)]
enum Owner {
    #[default]
    Root,
    Emitted(u32),
    Skipped(SymbolKind),
}

#[derive(Clone, Copy, Default)]
struct Scope {
    owner: Owner,
    file_namespace: Option<Owner>,
}

struct Walker<'a> {
    language: Language,
    source: &'a [u8],
    limits: &'a ExtractLimits,
    extraction: Extraction,
    retained_bytes: usize,
    base_count: usize,
    capped: bool,
    macros: rust_macros::Macros,
    receiver_types: ReceiverTypes,
    plain_scopes: PlainScopes,
    declared_methods: DeclaredMethods,
}

pub(super) fn extract(
    language: Language,
    tree: &Tree,
    source: &[u8],
    limits: &ExtractLimits,
    started: Instant,
) -> Result<Extraction, AdapterError> {
    let mut cursor = tree.walk();
    let mut scopes = vec![Scope::default()];
    let mut walker = Walker::new(language, tree, source, limits, started);
    loop {
        if started.elapsed() >= limits.timeout {
            return Err(AdapterError::Timeout);
        }
        let node = cursor.node();
        let depth = scopes.len() - 1;
        let mut imports = crate::imports::Collector {
            source,
            facts: &mut walker.extraction.imports,
            truncated: false,
            depth: limits.max_depth.saturating_sub(depth),
        };
        imports.visit(language, node);
        if imports.truncated {
            walker.extraction.status = ExtractionStatus::Partial;
        }
        let owner = walker.visit(node, &mut scopes[depth]);
        walker.visit_macro_arguments(node, scopes[depth].owner, depth);
        if walker.capped {
            return Ok(walker.extraction);
        }
        if depth < limits.max_depth {
            if cursor.goto_first_child() {
                scopes.push(Scope {
                    owner,
                    file_namespace: None,
                });
                continue;
            }
        } else if node.child_count() > 0 {
            walker.extraction.status = ExtractionStatus::Partial;
        }
        if !advance_sibling(&mut cursor, &mut scopes) {
            return Ok(walker.extraction);
        }
    }
}

fn advance_sibling(cursor: &mut TreeCursor<'_>, scopes: &mut Vec<Scope>) -> bool {
    while !cursor.goto_next_sibling() {
        if !cursor.goto_parent() {
            return false;
        }
        scopes.pop();
    }
    true
}

impl<'a> Walker<'a> {
    fn new(
        language: Language,
        tree: &Tree,
        source: &'a [u8],
        limits: &'a ExtractLimits,
        started: Instant,
    ) -> Self {
        let root = tree.root_node();
        let mut extracted_imports =
            crate::import_names::extract(language, root, source, started, limits.timeout);
        let plain_scopes = PlainScopes::new(
            language,
            root,
            source,
            std::mem::take(&mut extracted_imports.bindings),
            started,
            limits.timeout,
        );
        plain_scopes.settle_exports(language, root, &mut extracted_imports);
        Self {
            language,
            source,
            limits,
            extraction: Extraction {
                status: if root.has_error() {
                    ExtractionStatus::Partial
                } else {
                    ExtractionStatus::Ok
                },
                error_nodes: 0,
                skipped_symbols: 0,
                skipped_references: 0,
                dynamic_calls: 0,
                unsupported_calls: 0,
                symbols: Vec::new(),
                references: Vec::new(),
                imports: Vec::new(),
                import_names: extracted_imports.rows,
                import_names_complete: extracted_imports.complete,
            },
            retained_bytes: 0,
            base_count: 0,
            capped: false,
            macros: rust_macros::Macros::new(started),
            receiver_types: ReceiverTypes::new(language, root, source, started, limits.timeout),
            plain_scopes,
            declared_methods: DeclaredMethods::default(),
        }
    }

    fn visit(&mut self, node: Node<'_>, scope: &mut Scope) -> Owner {
        if node.is_error() || node.is_missing() {
            self.extraction.status = ExtractionStatus::Partial;
            self.extraction.error_nodes = self.extraction.error_nodes.saturating_add(1);
        }
        if grammar::namespace_boundary(node) {
            scope.file_namespace = None;
        }
        self.visit_call(node, scope.owner);
        let mut owner = scope.file_namespace.unwrap_or(scope.owner);
        if node.kind() == "property_promotion_parameter" {
            let Some(class) = self.promoted_owner(owner) else {
                return owner;
            };
            owner = class;
        }
        let Some(kind) = grammar::declaration(self.language, node, self.owner_kind(owner)) else {
            return owner;
        };
        if node.kind() == "namespace_definition"
            && node.child_by_field_name("name").is_none()
            && !node.has_error()
        {
            return owner;
        }
        let next_owner = self.visit_declaration(node, kind, owner);
        if grammar::file_scoped(node) {
            scope.file_namespace = Some(next_owner);
        }
        next_owner
    }

    fn visit_declaration(&mut self, node: Node<'_>, kind: SymbolKind, owner: Owner) -> Owner {
        let mut first = None;
        let mut saw_name = false;
        names::declarations(node, |name| {
            saw_name = true;
            match name.and_then(|name| self.symbol(node, name, kind, owner)) {
                Some(mut symbol) => {
                    self.hierarchy(node, &mut symbol);
                    crate::arity::record_parameters(self.language, self.source, node, &mut symbol);
                    crate::type_arity::record(self.language, node, &mut symbol);
                    first = first.or(self.emit(symbol));
                }
                None => self.note_skipped(),
            }
            !self.capped
        });
        if !saw_name {
            self.note_skipped();
        }
        first.map_or(Owner::Skipped(kind), Owner::Emitted)
    }

    fn symbol(
        &mut self,
        node: Node<'_>,
        name: Node<'_>,
        kind: SymbolKind,
        owner: Owner,
    ) -> Option<ExtractedSymbol> {
        let (parent, mut container) = self.parent_and_container(owner)?;
        if self.language == Language::Go && node.kind() == "method_declaration" {
            container = Some(go::receiver_name(self.source, node)?.to_owned());
        }
        let name = if kind == SymbolKind::Namespace {
            names::namespace(self.source, name, &mut container)?
        } else {
            name
        };
        let text = names::source_text(self.source, name)?;
        let text = if kind == SymbolKind::Impl {
            rust_impl_name(text)
        } else {
            Cow::Borrowed(text)
        };
        if text.chars().count() > names::MAX_NAME_CHARS {
            return None;
        }
        let definition_range = names::definition_range(script::decorated(node))?;
        let name_range = names::range(name)?;
        if name_range.start() < definition_range.start()
            || name_range.end() > definition_range.end()
            || self.source.get(node.byte_range()).is_none()
        {
            return None;
        }
        let value_type = self.property_value_type(node, kind, &text);
        Some(ExtractedSymbol {
            kind,
            name: text.into_owned(),
            container,
            range: definition_range,
            name_range,
            parent,
            bases: Vec::new(),
            extension_receiver: None,
            param_min: None,
            param_max: None,
            type_arity: None,
            value_type,
        })
    }

    /// Declared member type, or the constructor assignment of an untyped PHP property.
    fn property_value_type(
        &mut self,
        node: Node<'_>,
        kind: SymbolKind,
        name: &str,
    ) -> Option<String> {
        if let Some(ty) = value_types::declared_type(self.language, node, kind) {
            return self.receiver_types.value_type(self.source, ty);
        }
        if self.language == Language::Php && kind == SymbolKind::Property {
            return self
                .receiver_types
                .assigned_property_type(self.source, node, name);
        }
        None
    }

    fn emit(&mut self, symbol: ExtractedSymbol) -> Option<u32> {
        // The parameter counts and the type arity are fixed-size and included in size_of.
        let bytes = size_of::<ExtractedSymbol>()
            + symbol.name.len()
            + symbol.container.as_ref().map_or(0, String::len)
            + symbol.extension_receiver.as_ref().map_or(0, String::len)
            + symbol.value_type.as_ref().map_or(0, String::len)
            + symbol.bases.capacity() * size_of::<String>()
            + symbol.bases.iter().map(String::len).sum::<usize>();
        let ordinal = self.extraction.symbols.len();
        if ordinal >= self.limits.max_symbols.min(MAX_SYMBOLS)
            || self.retained_bytes + bytes > MAX_RETAINED_BYTES
        {
            self.extraction.status = ExtractionStatus::Partial;
            self.capped = true;
            return None;
        }
        self.retained_bytes += bytes;
        self.extraction.symbols.push(symbol);
        u32::try_from(ordinal).ok()
    }

    fn note_skipped(&mut self) {
        self.extraction.status = ExtractionStatus::Partial;
        self.extraction.skipped_symbols = self.extraction.skipped_symbols.saturating_add(1);
    }

    fn owner_kind(&self, owner: Owner) -> Option<SymbolKind> {
        match owner {
            Owner::Root => None,
            Owner::Emitted(ordinal) => Some(self.emitted(ordinal)?.kind),
            Owner::Skipped(kind) => Some(kind),
        }
    }

    /// A PHP promoted constructor parameter declares a property of the constructor's class.
    /// Promotion outside a `__construct` method declares nothing.
    fn promoted_owner(&self, constructor: Owner) -> Option<Owner> {
        let Owner::Emitted(ordinal) = constructor else {
            return None;
        };
        let symbol = self.emitted(ordinal)?;
        if symbol.kind != SymbolKind::Method || !symbol.name.eq_ignore_ascii_case("__construct") {
            return None;
        }
        Some(symbol.parent.map_or(Owner::Root, Owner::Emitted))
    }

    fn emitted(&self, ordinal: u32) -> Option<&ExtractedSymbol> {
        self.extraction.symbols.get(usize::try_from(ordinal).ok()?)
    }

    fn parent_and_container(&self, owner: Owner) -> Option<(Option<u32>, Option<String>)> {
        match owner {
            Owner::Root => Some((None, None)),
            Owner::Emitted(ordinal) => {
                let symbol = self.emitted(ordinal)?;
                let mut container = symbol.container.clone();
                names::append_segment(&mut container, &symbol.name)?;
                Some((Some(ordinal), container))
            }
            Owner::Skipped(_) => None,
        }
    }
}
