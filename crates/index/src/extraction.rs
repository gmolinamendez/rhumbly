use rhumbly_adapters::{AdapterError, extractor_for};
use rhumbly_core::{ContentHash, Extraction, ExtractionCounts, Language};
use rhumbly_store::{CacheKey, CachedExtraction, ExtractionOutcome, ExtractionState};
use std::{collections::HashSet, mem::size_of_val, time::Instant};

use crate::IndexLimits;

/// Versioned IDs supplied to the store for publication and lookup.
pub fn current_extractor_ids() -> [&'static str; Language::ALL.len()] {
    Language::ALL.map(|language| extractor_for(language).id().as_str())
}

const MAX_SYMBOLS: usize = 5_000_000;
const MAX_EXTRACTION_BYTES: usize = 128 * 1024 * 1024;

/// Per-extraction counts of syntax that produced no fact.
#[derive(Default)]
struct Skipped {
    dynamic_calls: u32,
    unsupported_calls: u32,
}

impl Skipped {
    fn of(extraction: &Extraction) -> Self {
        Self {
            dynamic_calls: extraction.dynamic_calls,
            unsupported_calls: extraction.unsupported_calls,
        }
    }
}

pub(super) struct Pending<'a> {
    cached: HashSet<CacheKey>,
    pub(super) reused: HashSet<CacheKey>,
    attempted: HashSet<CacheKey>,
    pub(super) new: Vec<CachedExtraction>,
    pub(super) counts: ExtractionCounts,
    limits: &'a IndexLimits,
    started: Instant,
    retained_bytes: usize,
    full: bool,
}

impl<'a> Pending<'a> {
    pub(super) fn new(
        cached: HashSet<CacheKey>,
        limits: &'a IndexLimits,
        started: Instant,
    ) -> Self {
        Self {
            cached,
            reused: HashSet::new(),
            attempted: HashSet::new(),
            new: Vec::new(),
            counts: ExtractionCounts::default(),
            limits,
            started,
            retained_bytes: 0,
            full: false,
        }
    }

    /// Records an unchanged file whose extraction is already cached.
    ///
    /// Returns false when this content has no reusable extraction, so the caller can read it.
    pub(super) fn note_unchanged(&mut self, hash: ContentHash, language: Language) -> bool {
        let key = (hash, extractor_for(language).id().as_str().to_owned());
        self.note_cached(&key)
    }

    fn note_cached(&mut self, key: &CacheKey) -> bool {
        if !self.cached.contains(key) {
            return false;
        }
        self.counts.extraction_cached += 1;
        self.reused.insert(key.clone());
        true
    }

    pub(super) fn extract(&mut self, hash: ContentHash, language: Language, source: &[u8]) {
        let adapter = extractor_for(language);
        let key = (hash, adapter.id().as_str().to_owned());
        if self.note_cached(&key) {
            return;
        }
        if self.attempted.contains(&key) {
            return;
        }
        let remaining = self
            .limits
            .extraction_deadline
            .saturating_sub(self.started.elapsed());
        if remaining.is_zero() || self.full || self.counts.new_symbols >= MAX_SYMBOLS {
            self.counts.extraction_skipped += 1;
            return;
        }
        let mut limits = self.limits.extraction;
        limits.timeout = limits.timeout.min(remaining);
        let (skipped, outcome) = match adapter.extract(source, &limits) {
            Ok(extraction) => (Skipped::of(&extraction), ExtractionOutcome::Ok(extraction)),
            Err(AdapterError::ParseFailed) => (Skipped::default(), ExtractionOutcome::Failed),
            Err(AdapterError::Timeout) => {
                self.counts.extraction_timeout += 1;
                self.attempted.insert(key);
                return;
            }
            Err(AdapterError::InputTooLarge) => {
                self.counts.extraction_skipped_large += 1;
                return;
            }
        };
        let cached = CachedExtraction::new(hash, key.1.clone(), language, source.len(), outcome);
        self.retain(key, cached, skipped);
    }

    fn retain(&mut self, key: CacheKey, cached: CachedExtraction, skipped: Skipped) {
        let bytes = retained_bytes(&cached);
        if self.retained_bytes + bytes > MAX_EXTRACTION_BYTES
            || self.counts.new_symbols + cached.symbols().len() > MAX_SYMBOLS
        {
            self.full = true;
            self.counts.extraction_skipped += 1;
            return;
        }
        match cached.state() {
            ExtractionState::Ok => self.counts.extracted += 1,
            ExtractionState::Partial => {
                self.counts.extracted += 1;
                self.counts.extraction_partial += 1;
            }
            ExtractionState::Failed => self.counts.extraction_failed += 1,
        }
        self.counts.extraction_skipped_symbols += cached.skipped_symbols() as usize;
        self.counts.new_symbols += cached.symbols().len();
        self.counts.new_references += cached.references().len();
        self.counts.extraction_skipped_references += cached.skipped_references() as usize;
        self.counts.dynamic_calls += skipped.dynamic_calls as usize;
        self.counts.unsupported_calls += skipped.unsupported_calls as usize;
        self.retained_bytes += bytes;
        self.attempted.insert(key);
        self.new.push(cached);
    }
}

fn retained_bytes(cached: &CachedExtraction) -> usize {
    let symbols = cached.symbols();
    let references = cached.references();
    size_of_val(symbols)
        + size_of_val(references)
        + size_of_val(cached.imports())
        + size_of_val(cached.import_names())
        + cached
            .imports()
            .iter()
            .map(|import| {
                import.target.capacity() + import.alias.as_ref().map_or(0, String::capacity)
            })
            .sum::<usize>()
        + cached
            .import_names()
            .iter()
            .map(|row| {
                row.local.as_ref().map_or(0, String::capacity)
                    + row.exported.as_ref().map_or(0, String::capacity)
                    + row.imported.capacity()
                    + row.module.as_ref().map_or(0, String::capacity)
            })
            .sum::<usize>()
        + symbols
            .iter()
            .map(|symbol| {
                symbol.name.capacity()
                    + symbol.container.as_ref().map_or(0, String::capacity)
                    + symbol
                        .extension_receiver
                        .as_ref()
                        .map_or(0, String::capacity)
                    + symbol.bases.capacity() * size_of::<String>()
                    + symbol.bases.iter().map(String::capacity).sum::<usize>()
                    + symbol.value_type.as_ref().map_or(0, String::capacity)
            })
            .sum::<usize>()
        + references
            .iter()
            .map(|reference| {
                reference.name.capacity()
                    + reference.qualifier.as_ref().map_or(0, String::capacity)
                    + reference.receiver_type.as_ref().map_or(0, String::capacity)
                    + reference.receiver_path.as_ref().map_or(0, String::capacity)
                    + reference
                        .receiver_class
                        .as_ref()
                        .map_or(0, String::capacity)
            })
            .sum::<usize>()
}
