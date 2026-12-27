use super::{
    clauses::{Access, Aliases, Property},
    parser::Parser,
    pattern::{Binding, ParseError},
    values::ValueSource,
};
use regex::RegexBuilder;
use rhumbly_core::Certainty;
use serde_json::Value;

const REGEX_SIZE_LIMIT: usize = 1 << 20;
const REGEX_DFA_LIMIT: usize = 1 << 20;

#[derive(Clone, Debug)]
pub(crate) enum Predicate {
    Any(Vec<Self>),
    All(Vec<Self>),
    Not(Box<Self>),
    Compare(Access, Operator),
}

#[derive(Clone, Debug)]
pub(crate) enum Operator {
    Equal(String),
    NotEqual(String),
    EqualNumber(i64),
    NotEqualNumber(i64),
    Contains(String),
    Starts(String),
    Ends(String),
    Regex(regex::Regex),
    In(Vec<String>),
    IsNull,
    IsNotNull,
    Strength {
        rank: u8,
        greater: bool,
        inclusive: bool,
    },
    NumberCompare {
        target: i64,
        greater: bool,
        inclusive: bool,
    },
}

impl Parser<'_> {
    pub(super) fn predicate(
        &mut self,
        aliases: &Aliases,
        depth: usize,
    ) -> Result<Predicate, ParseError> {
        if depth == 32 {
            return Err(self.error("at most 32 nested predicates"));
        }
        let mut predicates = vec![self.conjunction(aliases, depth)?];
        while self.keyword("OR") {
            predicates.push(self.conjunction(aliases, depth)?);
        }
        Ok(Predicate::Any(predicates))
    }

    fn conjunction(&mut self, aliases: &Aliases, depth: usize) -> Result<Predicate, ParseError> {
        let mut predicates = vec![self.condition(aliases, depth)?];
        while self.keyword("AND") {
            predicates.push(self.condition(aliases, depth)?);
        }
        Ok(Predicate::All(predicates))
    }

    fn condition(&mut self, aliases: &Aliases, depth: usize) -> Result<Predicate, ParseError> {
        if depth == 32 {
            return Err(self.error("at most 32 nested predicates"));
        }
        if self.keyword("NOT") {
            return Ok(Predicate::Not(Box::new(
                self.condition(aliases, depth + 1)?,
            )));
        }
        if self.eat("(") {
            let predicate = self.predicate(aliases, depth + 1)?;
            self.require(")")?;
            return Ok(predicate);
        }
        let (access, _) = self.access(aliases)?;
        let operator = self.operator(&access)?;
        Ok(Predicate::Compare(access, operator))
    }

    fn operator(&mut self, access: &Access) -> Result<Operator, ParseError> {
        if self.keyword("IS") {
            return if self.keyword("NOT") {
                self.require_keyword("NULL")?;
                Ok(Operator::IsNotNull)
            } else {
                self.require_keyword("NULL")?;
                Ok(Operator::IsNull)
            };
        }
        let allow_scalar = access.property.is_none() && access.binding == Binding::Value;
        if access.property.is_none() && !allow_scalar {
            return Err(self.error("a property in WHERE"));
        }
        if self.eat("=~") {
            let pattern = self.string()?;
            let regex = RegexBuilder::new(&pattern)
                .size_limit(REGEX_SIZE_LIMIT)
                .dfa_size_limit(REGEX_DFA_LIMIT)
                .build()?;
            Ok(Operator::Regex(regex))
        } else if self.eat("=") {
            if allow_scalar && self.next_is_number() {
                Ok(Operator::EqualNumber(self.signed_integer()?))
            } else {
                Ok(Operator::Equal(self.string()?))
            }
        } else if self.eat("!=") || self.eat("<>") {
            if allow_scalar && self.next_is_number() {
                Ok(Operator::NotEqualNumber(self.signed_integer()?))
            } else {
                Ok(Operator::NotEqual(self.string()?))
            }
        } else if self.keyword("CONTAINS") {
            Ok(Operator::Contains(self.string()?))
        } else if self.keyword("STARTS") {
            self.require_keyword("WITH")?;
            Ok(Operator::Starts(self.string()?))
        } else if self.keyword("ENDS") {
            self.require_keyword("WITH")?;
            Ok(Operator::Ends(self.string()?))
        } else if self.keyword("IN") {
            self.list()
        } else if let Some(greater) = self
            .eat(">")
            .then_some(true)
            .or_else(|| self.eat("<").then_some(false))
        {
            let inclusive = self.eat("=");
            if access.property == Some(Property::Certainty) {
                let rank =
                    certainty(&self.string()?).ok_or_else(|| self.error("a known certainty"))?;
                Ok(Operator::Strength {
                    rank,
                    greater,
                    inclusive,
                })
            } else if allow_scalar {
                Ok(Operator::NumberCompare {
                    target: self.signed_integer()?,
                    greater,
                    inclusive,
                })
            } else {
                Err(self.error("an ordering comparison on edge certainty"))
            }
        } else {
            Err(self.error("a WHERE comparison operator"))
        }
    }

    fn next_is_number(&self) -> bool {
        let rest = self.rest.trim_start();
        rest.starts_with(|c: char| c.is_ascii_digit())
            || (rest.starts_with('-') && rest[1..].starts_with(|c: char| c.is_ascii_digit()))
    }

    fn list(&mut self) -> Result<Operator, ParseError> {
        self.require("[")?;
        let mut values = Vec::new();
        if !self.eat("]") {
            loop {
                values.push(self.string()?);
                if !self.eat(",") {
                    break;
                }
            }
            self.require("]")?;
        }
        Ok(Operator::In(values))
    }
}

pub(super) fn certainty(text: &str) -> Option<u8> {
    [
        Certainty::Unresolved,
        Certainty::Candidate,
        Certainty::Inferred,
        Certainty::Explicit,
        Certainty::VerifiedStatic,
    ]
    .into_iter()
    .find(|value| value.as_str() == text)
    .map(Certainty::strength)
}

impl Predicate {
    pub(crate) fn matches(&self, bindings: &dyn ValueSource) -> bool {
        self.eval(bindings) == Some(true)
    }

    fn eval(&self, bindings: &dyn ValueSource) -> Option<bool> {
        match self {
            Self::Any(values) => {
                let mut saw_null = false;
                for value in values {
                    match value.eval(bindings) {
                        Some(true) => return Some(true),
                        Some(false) => {}
                        None => saw_null = true,
                    }
                }
                (!saw_null).then_some(false)
            }
            Self::All(values) => {
                let mut saw_null = false;
                for value in values {
                    match value.eval(bindings) {
                        Some(false) => return Some(false),
                        Some(true) => {}
                        None => saw_null = true,
                    }
                }
                (!saw_null).then_some(true)
            }
            Self::Not(value) => value.eval(bindings).map(|b| !b),
            Self::Compare(access, operator) => {
                let value = bindings.value(access);
                match (&value, operator) {
                    (_, Operator::IsNull) => Some(value.is_null()),
                    (_, Operator::IsNotNull) => Some(!value.is_null()),
                    (Value::Null, _) => None,
                    (Value::Array(values), _) => {
                        Some(values.iter().all(|v| operator.matches(v) == Some(true)))
                    }
                    _ => operator.matches(&value),
                }
            }
        }
    }
}

impl Operator {
    fn matches(&self, value: &Value) -> Option<bool> {
        match self {
            Self::IsNull => Some(value.is_null()),
            Self::IsNotNull => Some(!value.is_null()),
            Self::EqualNumber(target) => value.as_i64().map(|actual| actual == *target),
            Self::NotEqualNumber(target) => value.as_i64().map(|actual| actual != *target),
            Self::NumberCompare {
                target,
                greater,
                inclusive,
            } => value.as_i64().map(|actual| {
                (*inclusive && actual == *target)
                    || if *greater {
                        actual > *target
                    } else {
                        actual < *target
                    }
            }),
            Self::Equal(literal) => value.as_str().map(|text| text == literal),
            Self::NotEqual(literal) => value.as_str().map(|text| text != literal),
            Self::Contains(literal) => value.as_str().map(|text| text.contains(literal)),
            Self::Starts(literal) => value.as_str().map(|text| text.starts_with(literal)),
            Self::Ends(literal) => value.as_str().map(|text| text.ends_with(literal)),
            Self::Regex(regex) => value.as_str().map(|text| regex.is_match(text)),
            Self::In(values) => value
                .as_str()
                .map(|text| values.iter().any(|literal| text == literal)),
            Self::Strength {
                rank,
                greater,
                inclusive,
            } => Some(value.as_str().and_then(certainty).is_some_and(|actual| {
                (*inclusive && actual == *rank)
                    || if *greater {
                        actual > *rank
                    } else {
                        actual < *rank
                    }
            })),
        }
    }
}
