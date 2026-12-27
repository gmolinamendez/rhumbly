//! Joins ASP.NET route groups across methods and files.
//!
//! A route on a builder parameter has the prefix of the group its callers pass in. A file states
//! which builder each expression stands for. [`RouteLinks`] holds those statements for a set of
//! files and answers only when every use that may reach a method passes one known prefix.

mod builder;
mod callers;

use super::{
    AppCategory, AppFact, MAX_APP_INPUT_BYTES, MAX_FACT_TEXT_BYTES,
    frameworks::csharp::{groups::BUILDER_TYPES, links, uses},
};
pub(crate) use builder::{
    Base, Builder, BuilderCall, BuilderMethod, BuilderParameter, Callee, MAX_NAME_BYTES,
    RouteGroup, Usings,
};
use callers::{Index, Memo, Prefix};
use rhumbly_core::Certainty;
use std::{
    ops::Range,
    time::{Duration, Instant},
};

const PARSE_TIMEOUT: Duration = Duration::from_millis(250);

/// The call that supplied a route's group prefix.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PrefixSource {
    /// Index the caller gave to the file.
    pub file: usize,
    pub span: Range<usize>,
}

/// How a route's URL was settled.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RouteOutcome {
    /// The fact does not depend on other methods.
    Unchanged,
    Joined(Option<PrefixSource>),
    Unresolved,
    /// Unresolved because some file could not be read.
    Incomplete,
}

/// Builder methods and the uses of their names over a set of C# files.
pub struct RouteLinks {
    index: Index,
    memo: Memo,
    deadline: Instant,
}

impl RouteLinks {
    fn new(deadline: Instant) -> Self {
        Self {
            index: Index::default(),
            memo: Memo::default(),
            deadline,
        }
    }

    /// Reads `files` C# files through `read`, which fills the buffer and returns false when a file
    /// cannot be read. Also returns the first file that was not read, after which no caller list
    /// is known to be complete.
    pub fn read(
        files: usize,
        deadline: Instant,
        mut read: impl FnMut(usize, &mut Vec<u8>) -> bool,
    ) -> (Self, Option<usize>) {
        let mut links = Self::new(deadline);
        let mut buffer = Vec::new();
        for visit in [Self::declare, Self::add_uses] {
            for file in 0..files {
                if Instant::now() >= deadline
                    || !read(file, &mut buffer)
                    || visit(&mut links, file, &buffer).is_none()
                {
                    links.index.incomplete = true;
                    return (links, Some(file));
                }
            }
            if links.index.names.is_empty() {
                break;
            }
        }
        (links, None)
    }

    /// Marks that the list of files itself was cut.
    pub fn mark_incomplete(&mut self) {
        self.index.incomplete = true;
    }

    /// The links one file supplies. A method that other files can call has unknown callers.
    pub(crate) fn within_file(source: &[u8], timeout: Duration) -> Self {
        let mut links = Self::new(Instant::now() + timeout);
        links.index.single_file = true;
        links.index.incomplete =
            links.declare(0, source).is_none() || links.add_uses(0, source).is_none();
        links
    }

    fn file_deadline(&self) -> Instant {
        self.deadline.min(Instant::now() + PARSE_TIMEOUT)
    }

    fn declare(&mut self, file: usize, source: &[u8]) -> Option<()> {
        let relevant = std::str::from_utf8(source).map_or(true, |text| {
            BUILDER_TYPES.iter().any(|ty| text.contains(ty))
        });
        if relevant && source.len() > MAX_APP_INPUT_BYTES {
            return None;
        }
        if relevant {
            for method in links::methods(source, self.file_deadline())? {
                self.index.declare(file, method);
            }
        }
        Some(())
    }

    fn add_uses(&mut self, file: usize, source: &[u8]) -> Option<()> {
        // A generated file may be too large to parse. It only blocks the names it mentions.
        if source.len() > MAX_APP_INPUT_BYTES {
            let text = String::from_utf8_lossy(source);
            self.index.mark_mentioned(&text);
            return (!uses::may_use_globally(&text)).then_some(());
        }
        let relevant = std::str::from_utf8(source).map_or(true, |text| {
            uses::may_use_globally(text)
                || uses::words(text).any(|word| self.index.names.contains(word))
        });
        if relevant {
            let found = uses::uses(source, &self.index.names, self.file_deadline())?;
            self.index.add(file, found);
        }
        Some(())
    }

    /// Rewrites a route's name and certainty from the callers of its builder.
    pub fn settle(&mut self, file: usize, fact: &mut AppFact) -> RouteOutcome {
        let Some(group) = fact
            .group
            .as_deref()
            .filter(|_| fact.category == AppCategory::Route)
        else {
            return RouteOutcome::Unchanged;
        };
        let prefix = self
            .index
            .resolve(&mut self.memo, file, &group.builder, self.deadline);
        let outcome = match prefix {
            Prefix::Known(prefix, source)
                if prefix.len() + group.literal.len() < MAX_FACT_TEXT_BYTES =>
            {
                fact.name = join(&prefix, &group.literal);
                fact.certainty = Certainty::Inferred;
                return RouteOutcome::Joined(source);
            }
            Prefix::Incomplete => RouteOutcome::Incomplete,
            Prefix::Known(..) | Prefix::Uncalled | Prefix::Ambiguous => RouteOutcome::Unresolved,
        };
        fact.name.clone_from(&group.literal);
        fact.certainty = Certainty::Unresolved;
        outcome
    }
}

pub(crate) fn join(prefix: &str, suffix: &str) -> String {
    let prefix = prefix.trim_end_matches('/');
    if suffix.is_empty() && !prefix.is_empty() {
        return prefix.to_owned();
    }
    format!("{prefix}/{}", suffix.trim_start_matches('/'))
}
