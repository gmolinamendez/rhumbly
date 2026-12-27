use crate::CoreError;
use serde::Serialize;
use std::str::FromStr;

/// A syntactically declared definition kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolKind {
    /// Module.
    Module,
    /// Namespace.
    Namespace,
    /// Class.
    Class,
    /// Structure.
    Struct,
    /// Record.
    Record,
    /// Interface.
    Interface,
    /// Trait.
    Trait,
    /// Enumeration.
    Enum,
    /// Union.
    Union,
    /// Implementation block.
    Impl,
    /// Function.
    Function,
    /// Method.
    Method,
    /// Constructor.
    Constructor,
    /// Property.
    Property,
    /// Field.
    Field,
    /// Constant.
    Constant,
    /// Static item.
    Static,
    /// Type alias.
    TypeAlias,
    /// Macro.
    Macro,
    /// Delegate.
    Delegate,
    /// Event.
    Event,
}

impl SymbolKind {
    /// Types that may carry syntactically declared bases.
    pub const BASE_TYPES: &[Self] = &[
        Self::Class,
        Self::Struct,
        Self::Record,
        Self::Interface,
        Self::Trait,
        Self::Enum,
    ];

    /// Declarations that introduce a C# type identity and may record a generic arity.
    pub const CSHARP_TYPE_DECLARATIONS: &[Self] = &[
        Self::Class,
        Self::Struct,
        Self::Interface,
        Self::Record,
        Self::Delegate,
        Self::Enum,
    ];

    /// Returns the stable wire label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Module => "module",
            Self::Namespace => "namespace",
            Self::Class => "class",
            Self::Struct => "struct",
            Self::Record => "record",
            Self::Interface => "interface",
            Self::Trait => "trait",
            Self::Enum => "enum",
            Self::Union => "union",
            Self::Impl => "impl",
            Self::Function => "function",
            Self::Method => "method",
            Self::Constructor => "constructor",
            Self::Property => "property",
            Self::Field => "field",
            Self::Constant => "constant",
            Self::Static => "static",
            Self::TypeAlias => "type_alias",
            Self::Macro => "macro",
            Self::Delegate => "delegate",
            Self::Event => "event",
        }
    }

    /// Returns the English plural label for compact grouped headings.
    pub const fn plural_str(self) -> &'static str {
        match self {
            Self::Module => "modules",
            Self::Namespace => "namespaces",
            Self::Class => "classes",
            Self::Struct => "structs",
            Self::Record => "records",
            Self::Interface => "interfaces",
            Self::Trait => "traits",
            Self::Enum => "enums",
            Self::Union => "unions",
            Self::Impl => "impls",
            Self::Function => "functions",
            Self::Method => "methods",
            Self::Constructor => "constructors",
            Self::Property => "properties",
            Self::Field => "fields",
            Self::Constant => "constants",
            Self::Static => "statics",
            Self::TypeAlias => "type_aliases",
            Self::Macro => "macros",
            Self::Delegate => "delegates",
            Self::Event => "events",
        }
    }
}

impl FromStr for SymbolKind {
    type Err = CoreError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "module" => Ok(Self::Module),
            "namespace" => Ok(Self::Namespace),
            "class" => Ok(Self::Class),
            "struct" => Ok(Self::Struct),
            "record" => Ok(Self::Record),
            "interface" => Ok(Self::Interface),
            "trait" => Ok(Self::Trait),
            "enum" => Ok(Self::Enum),
            "union" => Ok(Self::Union),
            "impl" => Ok(Self::Impl),
            "function" => Ok(Self::Function),
            "method" => Ok(Self::Method),
            "constructor" => Ok(Self::Constructor),
            "property" => Ok(Self::Property),
            "field" => Ok(Self::Field),
            "constant" => Ok(Self::Constant),
            "static" => Ok(Self::Static),
            "type_alias" => Ok(Self::TypeAlias),
            "macro" => Ok(Self::Macro),
            "delegate" => Ok(Self::Delegate),
            "event" => Ok(Self::Event),
            _ => Err(CoreError::InvalidSymbolKind),
        }
    }
}
