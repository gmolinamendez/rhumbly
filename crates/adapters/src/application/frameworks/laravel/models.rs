use super::super::{argument, child, children, php, text};
use super::{Emitter, active, relations, within_depth};
use crate::application::AppCategory::*;
use crate::php_names::{Scope, qualify};
use rhumbly_core::Certainty::{self, Explicit, Inferred};
use tree_sitter::Node;

const MODEL_BASES: &[&str] = &[
    "Illuminate\\Database\\Eloquent\\Model",
    "Illuminate\\Database\\Eloquent\\Relations\\Pivot",
    "Illuminate\\Database\\Eloquent\\Relations\\MorphPivot",
    "Illuminate\\Foundation\\Auth\\User",
];

pub(super) fn class(node: Node<'_>, source: &[u8], scope: &Scope, output: &mut Emitter) {
    let Some((name, base, body)) = class_parts(node, source) else {
        return;
    };
    let base = scope.resolve(base);
    let fqn = qualify(&scope.namespace, name);
    if base.eq_ignore_ascii_case("Illuminate\\View\\Component") {
        let parts: Vec<_> = fqn.split('\\').collect();
        let tag = if parts.starts_with(&["App", "View", "Components"]) {
            &parts[3..]
        } else {
            &parts[parts.len() - 1..]
        };
        let tag = format!(
            "x-{}",
            tag.iter()
                .map(|part| kebab(part))
                .collect::<Vec<_>>()
                .join(".")
        );
        output.emit(
            node.byte_range(),
            BladeComponent,
            &tag,
            Some(&fqn),
            Inferred,
        );
        return;
    }
    let mut model = Model {
        source,
        scope,
        fqn: &fqn,
        certainty: Inferred,
    };
    if MODEL_BASES
        .iter()
        .any(|known| base.eq_ignore_ascii_case(known))
    {
        model.certainty = Explicit;
    } else if !scope.namespace.eq_ignore_ascii_case("App\\Models")
        && !model.declares_relation(body, output)
    {
        return;
    }
    model.extract(node, body, output);
}

fn class_parts<'tree, 'src>(
    node: Node<'tree>,
    source: &'src [u8],
) -> Option<(&'src str, &'src str, Node<'tree>)> {
    let name = text(node.child_by_field_name("name")?, source)?;
    let base = text(children(child(node, "base_clause")?).next()?, source)?;
    Some((name, base, node.child_by_field_name("body")?))
}

fn kebab(name: &str) -> String {
    let mut result = String::new();
    for (index, letter) in name.chars().enumerate() {
        if index > 0 && letter.is_uppercase() {
            result.push('-');
        }
        result.extend(letter.to_lowercase());
    }
    result
}

struct Model<'src, 'scope> {
    source: &'src [u8],
    scope: &'scope Scope,
    fqn: &'scope str,
    certainty: Certainty,
}

impl Model<'_, '_> {
    fn extract(&self, node: Node<'_>, body: Node<'_>, output: &mut Emitter) {
        let mut table = None;
        for member in children(body) {
            if !active(output) || !within_depth(member, output) {
                break;
            }
            if member.kind() == "property_declaration" {
                for property in children(member).filter(|part| part.kind() == "property_element") {
                    if !active(output) || !within_depth(property, output) {
                        break;
                    }
                    table = self.property(property, output).or(table);
                }
            }
        }
        output.emit(
            node.byte_range(),
            EloquentModel,
            self.fqn,
            table,
            self.certainty,
        );
        for method in children(body).filter(|node| node.kind() == "method_declaration") {
            if !active(output) || !within_depth(method, output) {
                break;
            }
            self.method(method, output);
        }
    }

    fn property(&self, node: Node<'_>, output: &mut Emitter) -> Option<&str> {
        let name = text(node.child_by_field_name("name")?, self.source)?;
        let value = node.child_by_field_name("default_value")?;
        if name == "$table" {
            return php::literal(value, self.source);
        }
        if name == "$casts" {
            self.casts(value, output);
        } else if let Some(kind @ ("fillable" | "guarded" | "hidden" | "visible" | "appends")) =
            name.strip_prefix('$')
        {
            for entry in array_entries(value) {
                if !active(output) || !within_depth(entry, output) {
                    break;
                }
                if let Some(attribute) = children(entry)
                    .last()
                    .and_then(|value| php::literal(value, self.source))
                {
                    self.emit(entry, EloquentAttribute, attribute, Some(kind), output);
                }
            }
        }
        None
    }

    fn casts(&self, node: Node<'_>, output: &mut Emitter) {
        for entry in array_entries(node) {
            if !active(output) || !within_depth(entry, output) {
                break;
            }
            let mut parts = children(entry);
            if let Some(key) = parts.next().and_then(|key| php::literal(key, self.source))
                && let Some(value) = parts.next()
                && let Some(cast) = php::literal(value, self.source)
                    .map(str::to_owned)
                    .or_else(|| self.class_constant(value))
            {
                self.emit(entry, EloquentCast, key, Some(&cast), output);
            }
        }
    }

    fn method(&self, node: Node<'_>, output: &mut Emitter) {
        let Some(name) = node
            .child_by_field_name("name")
            .and_then(|name| text(name, self.source))
        else {
            return;
        };
        if let Some(suffix) = name
            .strip_prefix("scope")
            .filter(|suffix| suffix.starts_with(|letter: char| letter.is_ascii_uppercase()))
        {
            let mut letters = suffix.chars();
            if let Some(first) = letters.next() {
                let scope: String = first.to_lowercase().chain(letters).collect();
                self.emit(node, EloquentScope, &scope, None, output);
            }
        } else if self.scope_attribute(node, output) {
            self.emit(node, EloquentScope, name, None, output);
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.returns(body, name, output);
        }
    }

    fn scope_attribute(&self, node: Node<'_>, output: &mut Emitter) -> bool {
        node.child_by_field_name("attributes")
            .into_iter()
            .flat_map(children)
            .flat_map(children)
            .filter(|node| node.kind() == "attribute")
            .take_while(|node| active(output) && within_depth(*node, output))
            .filter_map(|node| {
                children(node)
                    .next()
                    .and_then(|name| text(name, self.source))
            })
            .any(|name| {
                self.scope
                    .resolve(name)
                    .eq_ignore_ascii_case("Illuminate\\Database\\Eloquent\\Attributes\\Scope")
            })
    }

    /// Projects often put their own base class between models and Eloquent. A returned
    /// relation call identifies such a model without resolving that class's file.
    fn declares_relation(&self, body: Node<'_>, output: &mut Emitter) -> bool {
        children(body)
            .filter(|member| member.kind() == "method_declaration")
            .filter_map(|method| method.child_by_field_name("body"))
            .any(|body| {
                relations::returned_values(body, output)
                    .into_iter()
                    .any(|value| {
                        self.relation(value)
                            .is_some_and(|relation| relation.contains(':'))
                    })
            })
    }

    fn returns(&self, body: Node<'_>, method: &str, output: &mut Emitter) {
        for value in relations::returned_values(body, output) {
            if !active(output) {
                break;
            }
            if method.eq_ignore_ascii_case("casts") {
                self.casts(value, output);
            }
            if let Some(relation) = self.relation(value) {
                self.emit(value, EloquentRelation, method, Some(&relation), output);
            }
        }
    }

    fn relation(&self, node: Node<'_>) -> Option<String> {
        let (kind, arguments) = relations::call(node, self.source)?;
        if kind == "morphTo" {
            return Some(kind.to_owned());
        }
        let related = argument(children(arguments).next()?)?;
        let related = self
            .class_constant(related)
            .or_else(|| self.class_string(related))?;
        Some(format!("{kind}:{related}"))
    }

    /// Reads a class named by a string, which PHP always resolves from the global namespace.
    fn class_string(&self, node: Node<'_>) -> Option<String> {
        let name = php::literal(node, self.source)?.replace("\\\\", "\\");
        let name = name.trim_start_matches('\\');
        let valid = name.contains('\\')
            && name.split('\\').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            });
        valid.then(|| name.to_owned())
    }

    fn class_constant(&self, node: Node<'_>) -> Option<String> {
        if node.kind() != "class_constant_access_expression" {
            return None;
        }
        let class = php::binding_name(node, self.source)?;
        match class.to_ascii_lowercase().as_str() {
            "self" => Some(self.fqn.to_owned()),
            "parent" | "static" => None,
            _ => Some(self.scope.resolve(class)),
        }
    }

    fn emit(
        &self,
        node: Node<'_>,
        category: crate::application::AppCategory,
        suffix: &str,
        target: Option<&str>,
        output: &mut Emitter,
    ) {
        if !suffix.is_empty() && within_depth(node, output) {
            output.emit(
                node.byte_range(),
                category,
                &format!("{}.{suffix}", self.fqn),
                target,
                self.certainty,
            );
        }
    }
}

pub(super) fn array_entries(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    children(node).filter(move |entry| {
        node.kind() == "array_creation_expression" && entry.kind() == "array_element_initializer"
    })
}
