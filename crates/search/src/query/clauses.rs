use super::{
    parser::Parser,
    pattern::{Binding, ParseError},
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Aliases = BTreeMap<String, Binding>;

#[derive(Debug, Default)]
pub(super) struct Clauses {
    pub(super) projection: Option<Projection>,
    pub(super) order: Vec<Order>,
    pub(super) limit: Option<usize>,
}

#[derive(Debug)]
pub(crate) struct Projection {
    pub(crate) distinct: bool,
    pub(crate) items: Vec<(String, Expression)>,
}

#[derive(Debug)]
pub(crate) struct Order {
    pub(crate) key: OrderKey,
    pub(crate) descending: bool,
}

#[derive(Debug)]
pub(crate) enum OrderKey {
    Column(usize),
    Expression(Access),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Expression {
    Value(Access),
    Count {
        value: Option<Access>,
        distinct: bool,
    },
    Collect {
        value: Access,
        distinct: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Access {
    pub(crate) binding: Binding,
    pub(crate) alias: String,
    pub(crate) property: Option<Property>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Property {
    Name,
    QualifiedName,
    Category,
    Target,
    Kind,
    Language,
    Path,
    Certainty,
}

impl Parser<'_> {
    pub(super) fn ending_clauses(&mut self, aliases: &Aliases) -> Result<Clauses, ParseError> {
        let projection = self
            .keyword("RETURN")
            .then(|| self.projection(aliases))
            .transpose()?;
        let order = if self.keyword("ORDER") {
            self.require_keyword("BY")?;
            self.order(aliases, projection.as_ref())?
        } else {
            Vec::new()
        };
        let limit = self.keyword("LIMIT").then(|| self.number()).transpose()?;
        if !self.rest.trim_start().is_empty() {
            return Err(self.error("the end of the query"));
        }
        Ok(Clauses {
            projection,
            order,
            limit,
        })
    }

    pub(super) fn with_projection(
        &mut self,
        aliases: &Aliases,
    ) -> Result<(Projection, Aliases), ParseError> {
        let distinct = self.keyword("DISTINCT");
        let mut items = Vec::new();
        let mut names = BTreeSet::new();
        let mut next_aliases = Aliases::new();
        if self.eat("*") {
            for (alias, &binding) in aliases {
                names.insert(alias.clone());
                next_aliases.insert(alias.clone(), binding);
                items.push((
                    alias.clone(),
                    Expression::Value(Access {
                        binding,
                        alias: alias.clone(),
                        property: None,
                    }),
                ));
            }
            if !self.eat(",") {
                return Ok((Projection { distinct, items }, next_aliases));
            }
        }
        loop {
            let (expression, mut name) = self.expression(aliases)?;
            let has_as = self.keyword("AS");
            if has_as {
                name = self.identifier()?.to_owned();
            } else if !matches!(
                &expression,
                Expression::Value(access) if access.property.is_none()
            ) {
                return Err(self.error("AS <alias> for expression in WITH"));
            }
            if !names.insert(name.clone()) {
                return Err(self.error("a unique WITH column name"));
            }
            let binding = match &expression {
                Expression::Value(access) if access.property.is_none() => match access.binding {
                    Binding::Node(_) => Binding::Node(0),
                    Binding::Edge(_) => Binding::Edge(0),
                    Binding::VariableEdge(_) => Binding::VariableEdge(0),
                    Binding::Value => Binding::Value,
                },
                _ => Binding::Value,
            };
            next_aliases.insert(name.clone(), binding);
            items.push((name, expression));
            if !self.eat(",") {
                return Ok((Projection { distinct, items }, next_aliases));
            }
        }
    }

    fn projection(&mut self, aliases: &Aliases) -> Result<Projection, ParseError> {
        let distinct = self.keyword("DISTINCT");
        let mut items = Vec::new();
        let mut names = BTreeSet::new();
        loop {
            let (expression, mut name) = self.expression(aliases)?;
            if self.keyword("AS") {
                name = self.identifier()?.to_owned();
            }
            if !names.insert(name.clone()) {
                return Err(self.error("a unique RETURN column name"));
            }
            items.push((name, expression));
            if !self.eat(",") {
                return Ok(Projection { distinct, items });
            }
        }
    }

    pub(super) fn order(
        &mut self,
        aliases: &Aliases,
        projection: Option<&Projection>,
    ) -> Result<Vec<Order>, ParseError> {
        let mut order = Vec::new();
        loop {
            let start = self.rest;
            let name = self.identifier()?;
            let qualified = self.rest.trim_start().starts_with(['.', '(']);
            let column = projection.and_then(|p| {
                p.items
                    .iter()
                    .position(|(key, _)| !qualified && key == name)
            });
            let key = if let Some(column) = column {
                OrderKey::Column(column)
            } else {
                self.rest = start;
                let (expression, _) = self.expression(aliases)?;
                self.order_expression(projection, expression)?
            };
            let descending = self.keyword("DESC");
            if !descending {
                self.keyword("ASC");
            }
            order.push(Order { key, descending });
            if !self.eat(",") {
                return Ok(order);
            }
        }
    }

    fn order_expression(
        &self,
        projection: Option<&Projection>,
        expression: Expression,
    ) -> Result<OrderKey, ParseError> {
        if let Some(projection) = projection {
            if let Some(index) = projection
                .items
                .iter()
                .position(|(_, value)| *value == expression)
            {
                return Ok(OrderKey::Column(index));
            }
            if projection.distinct
                || projection.items.iter().any(|(_, value)| {
                    matches!(value, Expression::Count { .. } | Expression::Collect { .. })
                })
            {
                return Err(self.error(
                    "an ORDER BY expression included in RETURN with DISTINCT, COUNT or COLLECT",
                ));
            }
        }
        match expression {
            Expression::Value(value) => Ok(OrderKey::Expression(value)),
            Expression::Count { .. } | Expression::Collect { .. } => {
                Err(self.error("a projected aggregate expression in ORDER BY"))
            }
        }
    }

    fn expression(&mut self, aliases: &Aliases) -> Result<(Expression, String), ParseError> {
        let start = self.rest;
        if self.keyword("COUNT") && self.eat("(") {
            let distinct = self.keyword("DISTINCT");
            let (value, name) = if !distinct && self.eat("*") {
                (None, "*".to_owned())
            } else {
                let (value, name) = self.access(aliases)?;
                (Some(value), name)
            };
            self.require(")")?;
            let modifier = if distinct { "DISTINCT " } else { "" };
            return Ok((
                Expression::Count { value, distinct },
                format!("COUNT({modifier}{name})"),
            ));
        }
        self.rest = start;
        if self.keyword("COLLECT") && self.eat("(") {
            let distinct = self.keyword("DISTINCT");
            let (value, name) = self.access(aliases)?;
            self.require(")")?;
            let modifier = if distinct { "DISTINCT " } else { "" };
            return Ok((
                Expression::Collect { value, distinct },
                format!("COLLECT({modifier}{name})"),
            ));
        }
        self.rest = start;
        let (value, name) = self.access(aliases)?;
        Ok((Expression::Value(value), name))
    }

    pub(super) fn access(&mut self, aliases: &Aliases) -> Result<(Access, String), ParseError> {
        let alias = self.identifier()?;
        let binding = *aliases
            .get(alias)
            .ok_or_else(|| self.error("a bound alias"))?;
        let (property, name) = if self.eat(".") {
            let prop_name = self.identifier()?;
            let property = match (binding, prop_name) {
                (Binding::Value, _) => {
                    return Err(self.error("a scalar variable without property access"));
                }
                (_, "kind") => Property::Kind,
                (_, "path") => Property::Path,
                (Binding::Node(_), "name") => Property::Name,
                (Binding::Node(_), "qualified_name") => Property::QualifiedName,
                (Binding::Node(_), "category") => Property::Category,
                (Binding::Node(_), "target") => Property::Target,
                (Binding::Node(_), "language") => Property::Language,
                (Binding::Edge(_) | Binding::VariableEdge(_), "certainty") => Property::Certainty,
                _ => return Err(self.error("a property valid for this alias")),
            };
            (Some(property), format!("{alias}.{prop_name}"))
        } else {
            (None, alias.to_owned())
        };
        Ok((
            Access {
                binding,
                alias: alias.to_owned(),
                property,
            },
            name,
        ))
    }
}
