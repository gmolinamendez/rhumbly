//! Which route builder an expression stands for, read from one file.

use super::{Node, argument, child, children, links, literal, text};
use crate::application::{
    MAX_FACT_TEXT_BYTES,
    routes::{Base, Builder, MAX_NAME_BYTES, join},
};

const MAX_CHAIN: usize = 16;
const MAX_LOOKUP_NODES: usize = 4096;

/// The framework's endpoint conventions, which return the builder they are called on.
const CONVENTIONS: &[&str] = &[
    "AddEndpointFilter",
    "AddEndpointFilterFactory",
    "AllowAnonymous",
    "CacheOutput",
    "DisableAntiforgery",
    "DisableHttpMetrics",
    "DisableRateLimiting",
    "DisableRequestTimeout",
    "ExcludeFromDescription",
    "ProducesProblem",
    "ProducesValidationProblem",
    "RequireAuthorization",
    "RequireCors",
    "RequireHost",
    "RequireRateLimiting",
    "WithDescription",
    "WithDisplayName",
    "WithGroupName",
    "WithMetadata",
    "WithName",
    "WithOpenApi",
    "WithOrder",
    "WithRequestTimeout",
    "WithSummary",
    "WithTags",
];

/// Types whose extension methods can be called on the application or on a group.
pub(crate) const BUILDER_TYPES: [&str; 4] = [
    "IApplicationBuilder",
    "IEndpointRouteBuilder",
    "RouteGroupBuilder",
    "WebApplication",
];

/// What a simple name is bound to.
enum Binding<'tree> {
    Variable {
        declaration: Node<'tree>,
        initializer: Node<'tree>,
    },
    Builder(Base),
}

pub(super) fn builder(expression: Node<'_>, source: &[u8]) -> Option<Builder> {
    let mut budget = MAX_LOOKUP_NODES;
    resolve(expression, source, MAX_CHAIN, &mut budget)
}

fn resolve(node: Node<'_>, source: &[u8], depth: usize, budget: &mut usize) -> Option<Builder> {
    let depth = depth.checked_sub(1)?;
    if node.kind() == "identifier" {
        return match binding(node, source, budget)? {
            Binding::Variable {
                declaration,
                initializer,
            } => {
                let mut builder = resolve(initializer, source, depth, budget)?;
                widen(&mut builder, declaration);
                Some(builder)
            }
            Binding::Builder(base) => Some(plain(base, node)),
        };
    }
    let (function, arguments) = invocation(node)?;
    if builds_application(function, source) {
        return Some(plain(Base::Application, node));
    }
    let name = function.child_by_field_name("name")?;
    let method = text(child(name, "identifier").unwrap_or(name), source)?;
    let receiver = function.child_by_field_name("expression")?;
    let mut builder = resolve(receiver, source, depth, budget)?;
    if method == "MapGroup" {
        let route = literal(children(arguments).next().and_then(argument)?, source)?;
        builder.prefix = if builder.grouped {
            join(&builder.prefix, route)
        } else {
            route.to_owned()
        };
        if builder.prefix.len() > MAX_FACT_TEXT_BYTES {
            return None;
        }
        builder.grouped = true;
    } else if !CONVENTIONS.contains(&method) {
        if method.len() > MAX_NAME_BYTES {
            return None;
        }
        builder.through.push(method.to_owned());
    }
    widen(&mut builder, node);
    Some(builder)
}

fn plain(base: Base, node: Node<'_>) -> Builder {
    Builder {
        base,
        prefix: String::new(),
        grouped: false,
        through: Vec::new(),
        span: node.byte_range(),
    }
}

fn widen(builder: &mut Builder, node: Node<'_>) {
    builder.span.start = builder.span.start.min(node.start_byte());
    builder.span.end = builder.span.end.max(node.end_byte());
}

fn builds_application(function: Node<'_>, source: &[u8]) -> bool {
    let field = |name| {
        function
            .child_by_field_name(name)
            .and_then(|node| text(node, source))
    };
    match field("name") {
        Some("Build") => true,
        Some("Create") => field("expression")
            .is_some_and(|owner| owner.rsplit('.').next() == Some("WebApplication")),
        _ => false,
    }
}

fn invocation(node: Node<'_>) -> Option<(Node<'_>, Node<'_>)> {
    (node.kind() == "invocation_expression").then_some(())?;
    Some((
        node.child_by_field_name("function")?,
        node.child_by_field_name("arguments")?,
    ))
}

fn type_name<'a>(declaration: Node<'_>, source: &'a [u8]) -> Option<&'a str> {
    text(declaration.child_by_field_name("type")?, source)?
        .rsplit('.')
        .next()
}

/// The declared type of a parameter that the application or a route group can be passed to.
pub(super) fn accepted_type<'a>(parameter: Node<'_>, source: &'a [u8]) -> Option<&'a str> {
    type_name(parameter, source).filter(|name| BUILDER_TYPES.contains(name))
}

/// The declared type of a parameter that may receive a route group.
fn builder_type<'a>(parameter: Node<'_>, source: &'a [u8]) -> Option<&'a str> {
    type_name(parameter, source)
        .filter(|name| matches!(*name, "RouteGroupBuilder" | "IEndpointRouteBuilder"))
}

fn is_named(node: Node<'_>, name: &str, source: &[u8]) -> bool {
    node.child_by_field_name("name")
        .and_then(|node| text(node, source))
        == Some(name)
}

/// Looks outward for the declaration of a name. None when it is bound to something unknown.
fn binding<'tree>(
    receiver: Node<'tree>,
    source: &[u8],
    budget: &mut usize,
) -> Option<Binding<'tree>> {
    let name = text(receiver, source)?;
    let mut current = receiver;
    // A lambda may run after a captured variable changes.
    let mut captured = false;
    while let Some(scope) = current.parent() {
        match scope.kind() {
            "block" | "compilation_unit" => {
                if let Some(variable) = earlier_variable(current, name, source, budget)? {
                    return if captured {
                        None
                    } else {
                        bound_variable(variable, source)
                    };
                }
            }
            "lambda_expression" | "anonymous_method_expression" => {
                if let Some(found) = lambda_parameter(scope, name, source) {
                    return found.then_some(Binding::Builder(Base::Application));
                }
                captured = true;
            }
            "method_declaration" | "local_function_statement" | "constructor_declaration" => {
                if let Some(parameters) = scope.child_by_field_name("parameters")
                    && let Some((index, parameter)) = children(parameters)
                        .enumerate()
                        .find(|(_, parameter)| is_named(*parameter, name, source))
                {
                    return method_parameter(scope, parameter, index, source);
                }
            }
            "class_declaration" | "struct_declaration" | "record_declaration" => {
                if let Some(member) = member(scope, name, source) {
                    return (type_name(member, source) == Some("WebApplication"))
                        .then_some(Binding::Builder(Base::Application));
                }
            }
            _ => {}
        }
        current = scope;
    }
    (name == "app").then_some(Binding::Builder(Base::Application))
}

/// The variable of this name declared before a statement of the same block. None when the name
/// is assigned again in between or the lookup allowance ran out.
fn earlier_variable<'tree>(
    statement: Node<'tree>,
    name: &str,
    source: &[u8],
    budget: &mut usize,
) -> Option<Option<Node<'tree>>> {
    let mut previous = statement;
    while let Some(statement) = previous.prev_named_sibling() {
        // Each statement's text is searched, so long ones cost more.
        *budget = budget.checked_sub(1 + statement.byte_range().len() / 1024)?;
        previous = statement;
        if let Some(variable) = declaration(statement).and_then(|declaration| {
            children(declaration).find(|variable| is_named(*variable, name, source))
        }) {
            return Some(Some(variable));
        }
        if reassigns(statement, name, source, budget)? {
            return None;
        }
    }
    Some(None)
}

fn bound_variable<'tree>(variable: Node<'tree>, source: &[u8]) -> Option<Binding<'tree>> {
    if type_name(variable.parent()?, source) == Some("WebApplication") {
        return Some(Binding::Builder(Base::Application));
    }
    Some(Binding::Variable {
        declaration: variable,
        initializer: child(variable, "invocation_expression")?,
    })
}

fn method_parameter<'tree>(
    method: Node<'tree>,
    parameter: Node<'tree>,
    index: usize,
    source: &[u8],
) -> Option<Binding<'tree>> {
    if type_name(parameter, source) == Some("WebApplication") {
        return Some(Binding::Builder(Base::Application));
    }
    let endpoints = builder_type(parameter, source)? == "IEndpointRouteBuilder";
    Some(Binding::Builder(Base::Parameter {
        parameter: links::parameter(method, index, source)?,
        endpoints,
    }))
}

/// Whether a lambda parameter of this name is the application. None when there is no such one.
fn lambda_parameter(lambda: Node<'_>, name: &str, source: &[u8]) -> Option<bool> {
    let parameters = lambda.child_by_field_name("parameters")?;
    // An untyped lambda parameter is a bare name instead of a parameter list.
    if text(parameters, source) == Some(name) {
        return Some(endpoints_callback(lambda, source));
    }
    let parameter = children(parameters).find(|parameter| is_named(*parameter, name, source))?;
    Some(match type_name(parameter, source) {
        Some("WebApplication") => true,
        _ => endpoints_callback(lambda, source),
    })
}

/// `app.UseEndpoints(endpoints => ...)` passes the application's own route builder.
fn endpoints_callback(lambda: Node<'_>, source: &[u8]) -> bool {
    lambda
        .parent()
        .filter(|argument| argument.kind() == "argument")
        .and_then(|argument| argument.parent()?.parent())
        .and_then(invocation)
        .and_then(|(function, _)| text(function.child_by_field_name("name")?, source))
        == Some("UseEndpoints")
}

/// The declaration of a field, property or primary-constructor parameter.
fn member<'tree>(owner: Node<'tree>, name: &str, source: &[u8]) -> Option<Node<'tree>> {
    let parameter = child(owner, "parameter_list")
        .and_then(|list| children(list).find(|parameter| is_named(*parameter, name, source)));
    parameter.or_else(|| {
        children(owner.child_by_field_name("body")?).find_map(|member| match member.kind() {
            "property_declaration" => is_named(member, name, source).then_some(member),
            "field_declaration" => child(member, "variable_declaration").filter(|declaration| {
                children(*declaration).any(|variable| is_named(variable, name, source))
            }),
            _ => None,
        })
    })
}

fn declaration(statement: Node<'_>) -> Option<Node<'_>> {
    let statement = if statement.kind() == "global_statement" {
        child(statement, "local_declaration_statement")?
    } else {
        statement
    };
    (statement.kind() == "local_declaration_statement").then_some(())?;
    child(statement, "variable_declaration")
}

pub(super) fn walk(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut cursor = node.walk();
    let mut next = Some(node);
    std::iter::from_fn(move || {
        let current = next?;
        next = loop {
            if (cursor.node() == current && cursor.goto_first_child()) || cursor.goto_next_sibling()
            {
                break Some(cursor.node());
            }
            if !cursor.goto_parent() {
                break None;
            }
        };
        Some(current)
    })
}

/// Whether some spelling of the name is followed by an assignment, passed by reference or listed
/// in a deconstruction. A cheap check before the statement is walked.
fn may_assign(statement: &str, name: &str) -> bool {
    let deconstructs = [") =", ")="].iter().any(|text| statement.contains(text));
    statement.match_indices(name).any(|(at, _)| {
        let before = statement[..at].trim_end();
        let after = statement[at + name.len()..].trim_start();
        after.chars().take(4).any(|character| character == '=')
            || before.ends_with("ref")
            || before.ends_with("out")
            || deconstructs && after.starts_with([',', ')'])
    })
}

fn reassigns(node: Node<'_>, name: &str, source: &[u8], budget: &mut usize) -> Option<bool> {
    if !may_assign(text(node, source)?, name) {
        return Some(false);
    }
    for node in walk(node) {
        *budget = budget.checked_sub(1)?;
        let assigned = match node.kind() {
            "assignment_expression" => node.child_by_field_name("left"),
            "argument" => text(node, source)
                .is_some_and(|text| text.starts_with("ref ") || text.starts_with("out "))
                .then_some(node),
            _ => None,
        };
        let Some(assigned) = assigned else {
            continue;
        };
        // `group.Name = ...` changes a member, not the variable.
        let written = match assigned.kind() {
            "identifier" => text(assigned, source) == Some(name),
            "tuple_expression" | "argument" => walk(assigned)
                .any(|part| part.kind() == "identifier" && text(part, source) == Some(name)),
            _ => false,
        };
        if written {
            return Some(true);
        }
    }
    Some(false)
}
