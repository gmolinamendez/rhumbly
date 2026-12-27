mod parse;
pub(super) use parse::{NODE_LABELS, RELATIONSHIP_TYPES};

use super::{
    clauses::{Clauses, Order, Projection},
    parser::Parser,
    predicate::Predicate,
};
use crate::MAX_PATTERN_BYTES;
use rhumbly_core::{Language, SymbolKind};
use rhumbly_graph::NodeKind;
use std::collections::BTreeMap;
use thiserror::Error;

pub(super) const MAX_HOPS: usize = 3;
pub(super) const MAX_CHAINS: usize = 16;
pub(super) const MAX_FILTER_BYTES: usize = 256;
pub(super) const MAX_ALIAS_BYTES: usize = 32;

/// A rejected graph match expression.
#[derive(Debug, Error)]
pub enum ParseError {
    #[error("graph pattern exceeds {MAX_PATTERN_BYTES} bytes")]
    TooLong,
    #[error("graph pattern exceeds {MAX_HOPS} hops")]
    TooDeep,
    #[error("graph pattern exceeds {MAX_CHAINS} match patterns")]
    TooManyPatterns,
    #[error("invalid graph pattern at byte {offset}: expected {expected}")]
    Syntax {
        offset: usize,
        expected: &'static str,
    },
    #[error("invalid or oversized regex in WHERE: {0}")]
    InvalidRegex(#[from] regex::Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    Calls,
    Extends,
    Implements,
    Defines,
    DependsOn,
    Tests,
    ExposesRoute,
    References,
    Imports,
}

#[derive(Clone, Default, Debug)]
pub(crate) struct Node {
    pub(crate) alias: String,
    pub(crate) label: Option<NodeKind>,
    pub(crate) kind: Option<SymbolKind>,
    pub(crate) language: Option<Language>,
    pub(crate) name: Option<String>,
    pub(crate) path: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Chain {
    pub(crate) first: Node,
    pub(crate) hops: Vec<(Hop, Node)>,
}

#[derive(Debug)]
pub(crate) enum Stage {
    Match {
        optional: bool,
        patterns: Vec<Chain>,
        predicate: Option<Predicate>,
    },
    With {
        projection: Projection,
        order: Vec<Order>,
        limit: Option<usize>,
        predicate: Option<Predicate>,
    },
}

/// A validated, bounded, read-only graph pattern.
#[derive(Debug)]
pub struct Pattern {
    pub(super) clauses: Clauses,
    pub(crate) stages: Vec<Stage>,
}

impl Pattern {
    /// Parses a complete graph pattern, rejecting unsupported syntax.
    pub fn parse(input: &str) -> Result<Self, ParseError> {
        if input.len() > MAX_PATTERN_BYTES {
            return Err(ParseError::TooLong);
        }
        let mut parser = Parser { input, rest: input };
        let mut aliases = BTreeMap::new();
        let mut stages = Vec::new();
        let mut total_chains = 0usize;

        let optional = if parser.keyword("OPTIONAL") {
            parser.require_keyword("MATCH")?;
            true
        } else {
            parser.keyword("MATCH");
            false
        };
        stages.push(parser.match_stage(optional, &mut aliases, &mut total_chains)?);

        while parser.peek_keyword("MATCH")
            || parser.peek_keyword("OPTIONAL")
            || parser.peek_keyword("WITH")
        {
            if parser.keyword("MATCH") {
                stages.push(parser.match_stage(false, &mut aliases, &mut total_chains)?);
            } else if parser.keyword("OPTIONAL") {
                parser.require_keyword("MATCH")?;
                stages.push(parser.match_stage(true, &mut aliases, &mut total_chains)?);
            } else if parser.keyword("WITH") {
                stages.push(parser.with_stage(&mut aliases)?);
            }
        }

        let ending = parser.ending_clauses(&aliases)?;
        if matches!(stages.last(), Some(Stage::With { .. })) && ending.projection.is_none() {
            return Err(parser.error("RETURN or MATCH after WITH"));
        }

        Ok(Self {
            clauses: ending,
            stages,
        })
    }
}

impl Parser<'_> {
    fn match_stage(
        &mut self,
        optional: bool,
        aliases: &mut BTreeMap<String, Binding>,
        total_chains: &mut usize,
    ) -> Result<Stage, ParseError> {
        let mut patterns = Vec::new();
        loop {
            if *total_chains >= MAX_CHAINS {
                return Err(ParseError::TooManyPatterns);
            }
            *total_chains += 1;
            patterns.push(self.chain(aliases)?);
            if !self.eat(",") {
                break;
            }
        }
        let predicate = self
            .keyword("WHERE")
            .then(|| self.predicate(aliases, 0))
            .transpose()?;
        Ok(Stage::Match {
            optional,
            patterns,
            predicate,
        })
    }

    fn chain(&mut self, aliases: &mut BTreeMap<String, Binding>) -> Result<Chain, ParseError> {
        let first = self.node()?;
        bind_node(self, aliases, &first.alias, 0)?;
        let mut hops = Vec::new();
        while self.rest.trim_start().starts_with(['-', '<']) {
            if hops.len() == MAX_HOPS {
                return Err(ParseError::TooDeep);
            }
            let edges = self.edges()?;
            let node = self.node()?;
            if let Some(alias) = &edges.alias {
                let binding = if edges.variable {
                    Binding::VariableEdge(hops.len())
                } else {
                    Binding::Edge(hops.len())
                };
                if aliases.insert(alias.clone(), binding).is_some() {
                    return Err(self.error("a unique relationship alias"));
                }
            }
            bind_node(self, aliases, &node.alias, hops.len() + 1)?;
            hops.push((edges, node));
        }
        Ok(Chain { first, hops })
    }

    fn with_stage(&mut self, aliases: &mut BTreeMap<String, Binding>) -> Result<Stage, ParseError> {
        let (projection, next_aliases) = self.with_projection(aliases)?;
        let order = if self.keyword("ORDER") {
            self.require_keyword("BY")?;
            self.order(aliases, Some(&projection))?
        } else {
            Vec::new()
        };
        let limit = self.keyword("LIMIT").then(|| self.number()).transpose()?;
        *aliases = next_aliases;
        let predicate = self
            .keyword("WHERE")
            .then(|| self.predicate(aliases, 0))
            .transpose()?;
        Ok(Stage::With {
            projection,
            order,
            limit,
            predicate,
        })
    }
}

fn bind_node(
    parser: &Parser<'_>,
    aliases: &mut BTreeMap<String, Binding>,
    alias: &str,
    index: usize,
) -> Result<(), ParseError> {
    match aliases.get(alias) {
        None => {
            aliases.insert(alias.to_owned(), Binding::Node(index));
            Ok(())
        }
        Some(Binding::Node(_)) => Ok(()),
        Some(_) => Err(parser.error("a node variable")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Outgoing,
    Incoming,
    Undirected,
}

#[derive(Clone, Debug)]
pub(crate) struct Hop {
    pub(crate) kinds: Vec<EdgeKind>,
    pub(crate) alias: Option<String>,
    pub(crate) direction: Direction,
    pub(crate) min: usize,
    pub(crate) max: usize,
    pub(crate) variable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Binding {
    Node(usize),
    Edge(usize),
    VariableEdge(usize),
    Value,
}

impl EdgeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Calls => "calls",
            Self::Extends => "extends",
            Self::Implements => "implements",
            Self::Defines => "defines",
            Self::DependsOn => "depends_on",
            Self::Tests => "tests",
            Self::ExposesRoute => "exposes_route",
            Self::References => "references",
            Self::Imports => "imports",
        }
    }
}

/// Anchored literal segments with only '*' as a wildcard. Each interior match
/// consumes its prefix, leaving the shortest possible prefix for the next segment.
pub(crate) fn glob(pattern: &str, text: &str) -> bool {
    let Some((prefix, rest)) = pattern.split_once('*') else {
        return pattern == text;
    };
    let Some(text) = text.strip_prefix(prefix) else {
        return false;
    };
    let (middle, suffix) = rest.rsplit_once('*').unwrap_or(("", rest));
    let Some(mut text) = text.strip_suffix(suffix) else {
        return false;
    };
    for segment in middle.split('*').filter(|segment| !segment.is_empty()) {
        let Some((_, remaining)) = text.split_once(segment) else {
            return false;
        };
        text = remaining;
    }
    true
}
