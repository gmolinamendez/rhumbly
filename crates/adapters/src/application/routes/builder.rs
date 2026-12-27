//! What one file states about route builders.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

/// Longest method or type name kept, in bytes. A longer one leaves its file unread.
pub(crate) const MAX_NAME_BYTES: usize = 1024;

/// A method or local function parameter that receives a route builder.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct BuilderParameter {
    /// Name of the declaring type. None for a local function, which only its own file can call.
    pub(crate) owner: Option<String>,
    pub(crate) method: String,
    pub(crate) index: usize,
}

#[derive(Clone, Debug)]
pub(crate) enum Base {
    Application,
    Parameter {
        parameter: BuilderParameter,
        /// Declared as `IEndpointRouteBuilder`, which is the application unless a caller says
        /// otherwise.
        endpoints: bool,
    },
}

/// What a route builder expression stands for in its own file.
#[derive(Clone, Debug)]
pub(crate) struct Builder {
    pub(crate) base: Base,
    pub(crate) prefix: String,
    /// At least one `MapGroup` call contributed to the prefix.
    pub(crate) grouped: bool,
    /// Extension methods chained on the way. Each must return the builder it was called on.
    pub(crate) through: Vec<String>,
    pub(crate) span: Range<usize>,
}

/// A route whose full URL depends on callers or on chained extension methods.
#[derive(Clone, Debug)]
pub(crate) struct RouteGroup {
    pub(crate) builder: Builder,
    pub(crate) literal: String,
}

/// A method with a parameter that receives the application or a route group.
#[derive(Debug)]
pub(crate) struct BuilderMethod {
    pub(crate) parameter: BuilderParameter,
    /// The first parameter is written with `this`.
    pub(crate) extension: bool,
    pub(crate) is_static: bool,
    /// Declared in a static class, which no type can derive from.
    pub(crate) sealed_owner: bool,
    /// No other file can call it: a local function, or private in a type that is not partial.
    pub(crate) file_private: bool,
    /// An instance method that may run through a base type or interface, whose callers do not
    /// name this type.
    pub(crate) dispatched: bool,
    /// Another method of the same type has the same name.
    pub(crate) overloaded: bool,
    /// Declared as `RouteGroupBuilder`, which the application is not.
    pub(crate) group_only: bool,
    /// Chained extension calls when every return is the parameter itself.
    pub(crate) returns_parameter: Option<Vec<String>>,
}

/// What is written before a method name.
#[derive(Debug)]
pub(crate) enum Callee {
    /// `Map(...)` or `this.Map(...)`.
    Unqualified {
        /// A local function of this name is in scope.
        local: bool,
        /// Enclosing types, innermost first.
        owners: Vec<String>,
        /// An enclosing type declares a method of this name.
        own: bool,
        /// An enclosing type has, or in another part may have, a base type.
        inherits: bool,
    },
    /// `Name.Map(...)`, where the name is a type or a value.
    Named(String),
    /// A receiver that can only be a value, such as a call result.
    Value,
}

/// Any use of a builder method's name. A use that is not a plain call passes no known builder.
#[derive(Debug)]
pub(crate) struct BuilderCall {
    pub(crate) method: String,
    pub(crate) callee: Callee,
    pub(crate) receiver: Option<Builder>,
    /// Builders passed by position. None where the argument is not a known builder.
    pub(crate) arguments: Vec<Option<Builder>>,
    pub(crate) span: Range<usize>,
}

impl Builder {
    fn retained_bytes(&self) -> usize {
        let base = match &self.base {
            Base::Application => 0,
            Base::Parameter { parameter, .. } => {
                parameter.method.len() + parameter.owner.as_ref().map_or(0, String::len)
            }
        };
        size_of::<Self>() + base + self.prefix.len() + text_bytes(&self.through)
    }
}

impl BuilderMethod {
    pub(crate) fn retained_bytes(&self) -> usize {
        size_of::<Self>()
            + self.parameter.method.len()
            + self.parameter.owner.as_ref().map_or(0, String::len)
            + self.returns_parameter.as_deref().map_or(0, text_bytes)
    }
}

impl BuilderCall {
    pub(crate) fn retained_bytes(&self) -> usize {
        let callee = match &self.callee {
            Callee::Unqualified { owners, .. } => text_bytes(owners),
            Callee::Named(name) => name.len(),
            Callee::Value => 0,
        };
        let builders = self.arguments.iter().flatten().chain(&self.receiver);
        size_of::<Self>()
            + self.method.len()
            + callee
            + self.arguments.len() * size_of::<Option<Builder>>()
            + builders.map(Builder::retained_bytes).sum::<usize>()
    }
}

fn text_bytes(texts: &[String]) -> usize {
    texts
        .iter()
        .map(|text| size_of::<String>() + text.len())
        .sum()
}

/// Names that `using` directives bring into scope, by their last segment.
#[derive(Debug, Default)]
pub(crate) struct Usings {
    pub(crate) aliases: BTreeMap<String, String>,
    pub(crate) statics: BTreeSet<String>,
}

impl Usings {
    pub(crate) fn extend(&mut self, other: Self) {
        self.aliases.extend(other.aliases);
        self.statics.extend(other.statics);
    }
}
