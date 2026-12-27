use super::{CallSite, Enclosing};
use crate::{
    symbols::{SymbolHit, SymbolProvenance, source},
    verified::{Verified, VerifiedFiles},
};
use rhumbly_core::{
    Certainty, ContentHash, Language, RelativePath, Revision, split_arity, split_global,
};
use rhumbly_index::FileRecord;
use rhumbly_store::{CallDefinition, StoredReference};
use std::path::Path;

mod syntax;

pub(crate) struct Grounder<'a> {
    pub(crate) files: VerifiedFiles<&'a Path, &'a [FileRecord]>,
    revision: Option<&'a Revision>,
}

impl<'a> Grounder<'a> {
    pub(crate) fn new(
        root: &'a Path,
        files: &'a [FileRecord],
        revision: Option<&'a Revision>,
    ) -> Self {
        Self {
            files: VerifiedFiles::new(root, files),
            revision,
        }
    }

    pub(crate) fn definition(&mut self, definition: &CallDefinition) -> Option<SymbolHit> {
        let candidate = &definition.symbol;
        if !self.files.load(&candidate.path, candidate.file_hash) {
            return None;
        }
        let verified = self.files.cache.current()?;
        let hit = source::hit(
            candidate,
            &verified.buffer,
            |offset| verified.position(offset),
            self.revision,
        );
        self.files.skipped.invalid_index_entries += usize::from(hit.is_none());
        hit
    }

    // An unqualified C# creation expression also has receiver kind None.
    // Keep it out of implicit-this resolution without changing persisted call kinds.
    pub(super) fn object_creation(
        &mut self,
        definition: &CallDefinition,
        reference: &StoredReference,
    ) -> bool {
        let symbol = &definition.symbol;
        if !self.files.load(&symbol.path, symbol.file_hash) {
            return false;
        }
        let (Ok(start), Ok(name_start)) = (
            usize::try_from(reference.range.start()),
            usize::try_from(reference.name_range.start()),
        ) else {
            return false;
        };
        self.files
            .cache
            .current()
            .and_then(|file| file.buffer.get(start..name_start))
            .and_then(|prefix| prefix.strip_prefix(b"new"))
            .and_then(|tail| std::str::from_utf8(tail).ok())
            .and_then(|tail| tail.chars().next())
            .is_some_and(|character| character.is_whitespace() || character == '/')
    }

    pub(super) fn site(
        &mut self,
        location: Location<'_>,
        reference: &StoredReference,
        enclosing: Option<Enclosing>,
    ) -> Option<CallSite> {
        if !self.files.load(location.path, location.hash) {
            return None;
        }
        let verified = self.files.cache.current()?;
        let hit = self.anchored_site(verified, location, reference, enclosing);
        self.files.skipped.invalid_index_entries += usize::from(hit.is_none());
        hit
    }

    fn anchored_site(
        &self,
        verified: &Verified,
        location: Location<'_>,
        reference: &StoredReference,
        enclosing: Option<Enclosing>,
    ) -> Option<CallSite> {
        let start = usize::try_from(reference.name_range.start()).ok()?;
        let end = usize::try_from(reference.name_range.end()).ok()?;
        let call_end = usize::try_from(reference.range.end()).ok()?;
        if reference.range.is_empty()
            || reference.name_range.is_empty()
            || call_end > verified.buffer.len()
            || reference.range.start() > reference.name_range.start()
            || end > call_end
            || verified.buffer.get(start..end)? != reference.name.as_bytes()
        {
            return None;
        }
        let (line, column) = verified.position(start)?;
        Some(CallSite {
            path: location.path.clone(),
            language: location.language,
            kind: reference.kind,
            name: reference.name.clone(),
            receiver: reference.receiver,
            // The generic arity suffix and the global-namespace marker are resolution details, not
            // part of the reported hint.
            receiver_type: reference
                .receiver_type
                .as_deref()
                .map(|hint| split_global(split_arity(hint).0).0.to_owned()),
            qualifier: reference.qualifier.clone(),
            line,
            column,
            range: reference.range,
            name_range: reference.name_range,
            snippet: verified.line_snippet(start, end),
            enclosing,
            provenance: SymbolProvenance {
                revision: self.revision.cloned(),
                file_hash: location.hash,
                extractor: location.extractor.to_owned(),
                certainty: Certainty::Explicit,
            },
        })
    }
}

pub(super) struct Location<'a> {
    pub(super) path: &'a RelativePath,
    pub(super) hash: ContentHash,
    pub(super) extractor: &'a str,
    pub(super) language: Language,
}
