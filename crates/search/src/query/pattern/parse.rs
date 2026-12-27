use super::{Direction, EdgeKind, Hop, Node, ParseError};
use crate::query::parser::Parser;
use rhumbly_core::SymbolKind;
use rhumbly_graph::NodeKind;

pub(crate) const NODE_LABELS: &[&str] = &[
    "symbol",
    "file",
    "package",
    "route",
    "service",
    "infrastructure",
    "Function",
    "Method",
    "Class",
    "Interface",
    "Struct",
    "Enum",
    "Trait",
    "Module",
];
pub(crate) const RELATIONSHIP_TYPES: &[EdgeKind] = &[
    EdgeKind::Calls,
    EdgeKind::Extends,
    EdgeKind::Implements,
    EdgeKind::Defines,
    EdgeKind::DependsOn,
    EdgeKind::Tests,
    EdgeKind::ExposesRoute,
    EdgeKind::References,
    EdgeKind::Imports,
];

impl Parser<'_> {
    pub(super) fn node(&mut self) -> Result<Node, ParseError> {
        self.require("(")?;
        let mut node = Node {
            alias: self.identifier()?.to_owned(),
            ..Node::default()
        };
        if self.eat(":") {
            let name = self.identifier()?;
            let (label, kind) = Self::node_label(name).ok_or_else(|| {
                self.error(
                    "node label symbol, file, package, route, service, infrastructure, Function, Method, Class, Interface, Struct, Enum, Trait or Module",
                )
            })?;
            node.label = Some(label);
            node.kind = kind;
        }
        if self.eat("{") {
            loop {
                let key = self.identifier()?;
                self.require(":")?;
                self.filter(&mut node, key)?;
                if !self.eat(",") {
                    break;
                }
            }
            self.require("}")?;
        }
        self.require(")")?;
        Ok(node)
    }

    fn node_label(name: &str) -> Option<(NodeKind, Option<SymbolKind>)> {
        let category = match name.to_ascii_lowercase().as_str() {
            "symbol" | "function" | "method" | "class" | "interface" | "struct" | "enum"
            | "trait" => NodeKind::Symbol,
            "file" => NodeKind::File,
            "package" | "module" => NodeKind::Package,
            "route" => NodeKind::Route,
            "service" => NodeKind::Service,
            "infrastructure" => NodeKind::Infrastructure,
            _ => return None,
        };
        let kind = match name.to_ascii_lowercase().as_str() {
            "function" => Some(SymbolKind::Function),
            "method" => Some(SymbolKind::Method),
            "class" => Some(SymbolKind::Class),
            "interface" => Some(SymbolKind::Interface),
            "struct" => Some(SymbolKind::Struct),
            "enum" => Some(SymbolKind::Enum),
            "trait" => Some(SymbolKind::Trait),
            _ => None,
        };
        Some((category, kind))
    }

    fn filter(&mut self, node: &mut Node, key: &str) -> Result<(), ParseError> {
        let value = self.string()?;
        if value.is_empty() {
            return Err(self.error("a nonempty node filter"));
        }
        match key {
            "kind" if node.kind.is_none() => {
                node.kind = Some(
                    value
                        .parse()
                        .map_err(|_| self.error("a known symbol kind"))?,
                );
            }
            "language" if node.language.is_none() => {
                node.language = Some(value.parse().map_err(|_| {
                    self.error("rust, csharp, php, typescript, javascript, python or go")
                })?);
            }
            "name" if node.name.is_none() => node.name = Some(value),
            "path" if node.path.is_none() => node.path = Some(value),
            _ => return Err(self.error("a unique filter key: kind, language, name or path")),
        }
        Ok(())
    }

    pub(super) fn edges(&mut self) -> Result<Hop, ParseError> {
        let incoming = self.eat("<-");
        if !incoming {
            self.require("-")?;
        }
        self.require("[")?;
        let alias = if self.eat(":") {
            None
        } else {
            let alias = self.identifier()?.to_owned();
            self.require(":")?;
            Some(alias)
        };
        let mut kinds = Vec::new();
        loop {
            let name = self.identifier()?;
            let kind = RELATIONSHIP_TYPES.iter().copied()
                .find(|kind| kind.as_str().eq_ignore_ascii_case(name))
                .ok_or_else(|| self.error(
                    "relationship calls, extends, implements, defines, depends_on, tests, exposes_route, references or imports",
                ))?;
            if kinds.contains(&kind) {
                return Err(self.error("a unique relationship type"));
            }
            kinds.push(kind);
            if !self.eat("|") {
                break;
            }
        }
        let variable = self.eat("*");
        let (min, max) = if variable { self.length()? } else { (1, 1) };
        self.require("]")?;
        let direction = if !incoming && self.eat("->") {
            Direction::Outgoing
        } else {
            self.require("-")?;
            if incoming {
                Direction::Incoming
            } else {
                Direction::Undirected
            }
        };
        Ok(Hop {
            kinds,
            alias,
            direction,
            min,
            max,
            variable,
        })
    }

    fn length(&mut self) -> Result<(usize, usize), ParseError> {
        let (min, max) = if self.eat("..") {
            (1, self.number()?)
        } else if self.rest.trim_start().starts_with(']') {
            (1, 5)
        } else {
            let min = self.number()?;
            let max = if !self.eat("..") {
                min
            } else if self.rest.trim_start().starts_with(']') {
                5
            } else {
                self.number()?
            };
            (min, max)
        };
        if !(1..=5).contains(&min) || !(min..=5).contains(&max) {
            return Err(self.error("a hop range within 1 to 5"));
        }
        Ok((min, max))
    }
}
