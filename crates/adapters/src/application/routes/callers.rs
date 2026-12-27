//! Which prefix the callers of a builder method agree on.

use super::{
    Base, Builder, BuilderCall, BuilderMethod, BuilderParameter, Callee, PrefixSource, Usings, join,
};
use crate::application::{
    MAX_FACT_TEXT_BYTES,
    frameworks::csharp::uses::{Uses, words},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

const MAX_FORWARDS: usize = 32;
/// Source text kept for the uses of all files. More leaves every caller list incomplete.
const MAX_RETAINED_BYTES: usize = 32 << 20;

#[derive(Clone, Debug)]
pub(super) enum Prefix {
    Known(String, Option<PrefixSource>),
    Uncalled,
    Ambiguous,
    /// A file that could not be read may hold another call.
    Incomplete,
}

/// Settled answers. An entry is stored as undecided while it is computed, which ends cycles.
#[derive(Default)]
pub(super) struct Memo {
    prefixes: BTreeMap<(usize, BuilderParameter), Prefix>,
    returns: BTreeMap<String, bool>,
    depth: usize,
}

#[derive(Default)]
pub(super) struct Index {
    methods: BTreeMap<String, Vec<(usize, BuilderMethod)>>,
    /// Declaring types of each method name.
    owners: BTreeMap<String, BTreeSet<String>>,
    calls: BTreeMap<String, Vec<(usize, BuilderCall)>>,
    pub(super) names: BTreeSet<String>,
    usings: BTreeMap<usize, Usings>,
    global_usings: Usings,
    /// Names written where a call cannot be read: in a syntax error or an oversized file.
    damaged: BTreeSet<String>,
    retained_bytes: usize,
    pub(super) incomplete: bool,
    pub(super) single_file: bool,
}

impl Index {
    /// False once the kept text exceeds its cap, which leaves every caller list incomplete.
    fn retain(&mut self, bytes: usize) -> bool {
        self.retained_bytes += bytes;
        self.incomplete |= self.retained_bytes > MAX_RETAINED_BYTES;
        self.retained_bytes <= MAX_RETAINED_BYTES
    }

    /// Blocks joins for the requested names that an unparsed source mentions.
    pub(super) fn mark_mentioned(&mut self, text: &str) {
        let mentioned = words(text).filter(|word| self.names.contains(*word));
        self.damaged.extend(mentioned.map(str::to_owned));
    }

    pub(super) fn declare(&mut self, file: usize, method: BuilderMethod) {
        if !self.retain(method.retained_bytes()) {
            return;
        }
        let name = method.parameter.method.clone();
        if let Some(owner) = &method.parameter.owner {
            let owners = self.owners.entry(name.clone()).or_default();
            owners.insert(owner.clone());
        }
        self.names.insert(name.clone());
        self.methods.entry(name).or_default().push((file, method));
    }

    pub(super) fn add(&mut self, file: usize, uses: Uses) {
        self.damaged.extend(uses.damaged);
        self.usings.insert(file, uses.usings);
        self.global_usings.extend(uses.global_usings);
        for call in uses.calls {
            if !self.retain(call.retained_bytes()) {
                return;
            }
            let calls = self.calls.entry(call.method.clone()).or_default();
            calls.push((file, call));
        }
    }

    pub(super) fn resolve(
        &self,
        memo: &mut Memo,
        file: usize,
        builder: &Builder,
        deadline: Instant,
    ) -> Prefix {
        for name in &builder.through {
            if self.single_file || self.incomplete {
                return Prefix::Incomplete;
            }
            if !self.returns_receiver(memo, name) {
                return Prefix::Ambiguous;
            }
        }
        let Base::Parameter {
            parameter,
            endpoints,
        } = &builder.base
        else {
            return Prefix::Known(builder.prefix.clone(), None);
        };
        match self.passed(memo, file, parameter, deadline) {
            Prefix::Known(prefix, _)
                if prefix.len() + builder.prefix.len() > MAX_FACT_TEXT_BYTES =>
            {
                Prefix::Ambiguous
            }
            Prefix::Known(prefix, source) if builder.grouped => {
                Prefix::Known(join(&prefix, &builder.prefix), source)
            }
            Prefix::Uncalled if *endpoints && builder.grouped => {
                Prefix::Known(builder.prefix.clone(), None)
            }
            other => other,
        }
    }

    /// Whether a chained call returns the builder it is made on.
    fn returns_receiver(&self, memo: &mut Memo, name: &str) -> bool {
        if let Some(known) = memo.returns.get(name) {
            return *known;
        }
        memo.returns.insert(name.to_owned(), false);
        let methods = self.methods.get(name).map_or(&[][..], Vec::as_slice);
        let [(_, method)] = methods else {
            return false;
        };
        let returns = memo.depth < MAX_FORWARDS
            && method.extension
            && !method.overloaded
            && method.parameter.index == 0
            && method.returns_parameter.as_ref().is_some_and(|through| {
                memo.depth += 1;
                let all = through.iter().all(|name| self.returns_receiver(memo, name));
                memo.depth -= 1;
                all
            });
        memo.returns.insert(name.to_owned(), returns);
        returns
    }

    /// The one prefix that all callers pass for a parameter.
    fn passed(
        &self,
        memo: &mut Memo,
        file: usize,
        parameter: &BuilderParameter,
        deadline: Instant,
    ) -> Prefix {
        if self.incomplete || self.damaged.contains(&parameter.method) {
            return Prefix::Incomplete;
        }
        if memo.depth >= MAX_FORWARDS {
            return Prefix::Ambiguous;
        }
        // Only a local function depends on the file that asks.
        let key = (
            parameter.owner.as_ref().map_or(file, |_| 0),
            parameter.clone(),
        );
        if let Some(known) = memo.prefixes.get(&key) {
            return known.clone();
        }
        memo.prefixes.insert(key.clone(), Prefix::Ambiguous);
        memo.depth += 1;
        let prefix = self.agreed(memo, file, parameter, deadline);
        memo.depth -= 1;
        memo.prefixes.insert(key, prefix.clone());
        prefix
    }

    fn agreed(
        &self,
        memo: &mut Memo,
        file: usize,
        parameter: &BuilderParameter,
        deadline: Instant,
    ) -> Prefix {
        let Some((declared_in, method)) = self.declaration(file, parameter) else {
            return Prefix::Ambiguous;
        };
        if self.single_file && !method.file_private {
            return Prefix::Incomplete;
        }
        let mut agreed: Option<(String, PrefixSource)> = None;
        for (called_in, call) in self.calls.get(&parameter.method).into_iter().flatten() {
            if Instant::now() >= deadline {
                return Prefix::Incomplete;
            }
            let Some(passed) = self.reaches((declared_in, method), (*called_in, call)) else {
                continue;
            };
            // The application is not a RouteGroupBuilder, so such a call means another method.
            let Some(builder) = passed.filter(|builder| {
                !method.group_only || builder.grouped || !matches!(builder.base, Base::Application)
            }) else {
                return Prefix::Ambiguous;
            };
            let prefix = match self.resolve(memo, *called_in, builder, deadline) {
                Prefix::Known(prefix, _) => prefix,
                Prefix::Incomplete => return Prefix::Incomplete,
                Prefix::Uncalled | Prefix::Ambiguous => return Prefix::Ambiguous,
            };
            if let Some((known, _)) = &agreed {
                if *known != prefix {
                    return Prefix::Ambiguous;
                }
                continue;
            }
            let start = builder.span.start.min(call.span.start);
            let source = PrefixSource {
                file: *called_in,
                span: start..builder.span.end.max(call.span.end),
            };
            agreed = Some((prefix, source));
        }
        match agreed {
            Some((prefix, source)) => Prefix::Known(prefix, Some(source)),
            // Code outside the index may call it through the base type or interface.
            None if method.dispatched => Prefix::Ambiguous,
            None => Prefix::Uncalled,
        }
    }

    /// The only declaration a parameter can mean. An extension call does not name the declaring
    /// type, so two extensions of one name are indistinguishable.
    fn declaration(
        &self,
        file: usize,
        parameter: &BuilderParameter,
    ) -> Option<(usize, &BuilderMethod)> {
        let methods = self.methods.get(&parameter.method)?;
        let mut declared = methods.iter().filter(|(declared_in, method)| {
            method.parameter == *parameter && (parameter.owner.is_some() || *declared_in == file)
        });
        let (declared_in, method) = declared.next()?;
        let shared = method.extension
            && methods.iter().any(|(_, other)| {
                other.extension && other.parameter.owner != method.parameter.owner
            });
        (declared.next().is_none() && !method.overloaded && !shared)
            .then_some((*declared_in, method))
    }

    /// None when the use cannot mean the method; otherwise the builder it passes, if known.
    /// A use is ruled out only for a stated reason, so an unread form blocks the join.
    fn reaches<'a>(
        &self,
        (declared_in, method): (usize, &BuilderMethod),
        (called_in, call): (usize, &'a BuilderCall),
    ) -> Option<Option<&'a Builder>> {
        let positional = |index: usize| call.arguments.get(index).and_then(Option::as_ref);
        let index = method.parameter.index;
        let Some(owner) = &method.parameter.owner else {
            let local = matches!(call.callee, Callee::Unqualified { local: true, .. });
            return (local && called_in == declared_in).then(|| positional(index));
        };
        let extended = || match index.checked_sub(1) {
            None => call.receiver.as_ref(),
            Some(index) => positional(index),
        };
        let usings = self.usings.get(&called_in);
        match &call.callee {
            Callee::Unqualified { local: true, .. } => None,
            Callee::Unqualified { owners, .. } if owners.contains(owner) => Some(positional(index)),
            Callee::Unqualified { own, inherits, .. } => {
                let imported = self.global_usings.statics.contains(owner)
                    || usings.is_some_and(|usings| usings.statics.contains(owner));
                // The other type may be the base whose declaration this method implements.
                let dispatches = *own && method.dispatched;
                (!own && imported || dispatches || *inherits && !method.sealed_owner)
                    .then_some(None)
            }
            Callee::Named(written) => {
                let name = usings
                    .and_then(|usings| usings.aliases.get(written))
                    .or_else(|| self.global_usings.aliases.get(written))
                    .unwrap_or(written);
                if name == owner {
                    return Some(positional(index));
                }
                let other_type = self
                    .owners
                    .get(&call.method)
                    .is_some_and(|owners| owners.contains(name));
                if other_type && call.receiver.is_none() {
                    None
                } else if method.extension {
                    Some(extended())
                } else {
                    // A type that derives from the owner also names its static methods. Types
                    // start with an uppercase letter by convention, unlike locals and fields.
                    let value = name.starts_with(|first: char| !first.is_uppercase());
                    (!method.is_static || !method.sealed_owner && !value).then_some(None)
                }
            }
            Callee::Value if method.extension => Some(extended()),
            Callee::Value => (!method.is_static).then_some(None),
        }
    }
}
