use crate::{
    BudgetFormat, LEXICAL_EXTRACTOR, SearchError,
    budget::digits,
    calls::{CallSite, TextReference, state::State},
    content,
    deadline::Deadline,
    matcher::identifier_matcher,
    symbols::SymbolProvenance,
};
use grep_matcher::Match;
use grep_regex::RegexMatcher;
use grep_searcher::Searcher;
use rhumbly_adapters::NavigationSyntax;
use rhumbly_core::{ByteRange, Certainty, Language, RelativePath, SymbolKind, language_for_path};
use rhumbly_store::{DefinitionScan, FileRecord};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

type Ranges<'a> = BTreeMap<&'a RelativePath, BTreeSet<(u64, u64)>>;

/// Whether other lines with the name are of interest: it has no call, or names more than calls.
pub(in crate::calls) fn applies(
    state: &State<'_, '_>,
    definitions: &DefinitionScan,
    sites: &[CallSite],
) -> bool {
    !eligible_languages(definitions, without_calls(state, sites)).is_empty()
}

fn without_calls(state: &State<'_, '_>, sites: &[CallSite]) -> bool {
    sites.is_empty() && state.pack.reason.is_none()
}

pub(in crate::calls) fn scan(
    state: &mut State<'_, '_>,
    name: &str,
    definitions: &DefinitionScan,
    sites: &[CallSite],
    excluded_calls: &[(RelativePath, ByteRange)],
) -> Result<Vec<TextReference>, SearchError> {
    let languages = eligible_languages(definitions, without_calls(state, sites));
    if languages.is_empty() || state.full() {
        return Ok(Vec::new());
    }
    let mut scan = Scan {
        matcher: identifier_matcher(name, state.request.ignore_case)?,
        searcher: content::searcher(),
        excluded: exclusions(definitions, excluded_calls),
        matches: Vec::new(),
    };
    for file in &state.snapshot.files {
        if state.full() {
            break;
        }
        if let Some(language) = language_for_path(&file.path).filter(|&language| {
            languages.contains(&family(language))
                && state
                    .request
                    .language
                    .is_none_or(|wanted| wanted == language)
        }) {
            scan.file(state, file, language)?;
        }
    }
    state.stopped();
    Ok(scan.matches)
}

struct Scan<'a> {
    matcher: RegexMatcher,
    searcher: Searcher,
    excluded: Ranges<'a>,
    matches: Vec<TextReference>,
}

impl Scan<'_> {
    fn file(
        &mut self,
        state: &mut State<'_, '_>,
        file: &FileRecord,
        language: Language,
    ) -> Result<(), SearchError> {
        let Some(hash) = file.content_hash else {
            return Ok(());
        };
        let Some(bytes) = state.ground.files.bytes(&file.path, &hash) else {
            return Ok(());
        };
        if bytes.contains(&0) {
            state.ground.files.skipped.binary_files += 1;
            return Ok(());
        }
        let deadline = state.deadline;
        let cap = state.request.limits.omitted_cap;
        let format = state.request.format;
        let mut first_in_file = true;
        let mut plain_charged = false;
        let mut syntax = FileSyntax::new(language, bytes, self.excluded.get(&file.path));
        content::scan_matches(
            &mut self.searcher,
            &self.matcher,
            bytes,
            |line, offset, source, matched| {
                if deadline.expired() || state.pack.counted(cap) {
                    return Ok(false);
                }
                if let Some((range, syntax_filtered)) =
                    syntax.reference(line, offset, source, matched, deadline)?
                {
                    if deadline.expired() {
                        return Ok(false);
                    }
                    let add_plain = !syntax_filtered && !plain_charged;
                    if state.pack.offer(cost(
                        format,
                        &file.path,
                        line,
                        self.matches.is_empty(),
                        first_in_file,
                        add_plain,
                    )) {
                        self.matches.push(TextReference {
                            path: file.path.clone(),
                            language,
                            line,
                            column: matched.start() as u64 + 1,
                            range,
                            syntax_filtered,
                            provenance: SymbolProvenance {
                                revision: state.snapshot.generation.revision.clone(),
                                file_hash: hash,
                                extractor: LEXICAL_EXTRACTOR.to_owned(),
                                certainty: Certainty::Candidate,
                            },
                        });
                        first_in_file = false;
                        plain_charged |= !syntax_filtered;
                    }
                }
                Ok(true)
            },
        )
    }
}

struct FileSyntax<'a> {
    language: Language,
    bytes: &'a [u8],
    excluded: Option<&'a BTreeSet<(u64, u64)>>,
    tree: Option<Option<NavigationSyntax>>,
    // One eligible occurrence per line. Invalid UTF-8 lines are skipped like content search.
    matched_line: u64,
}

impl<'a> FileSyntax<'a> {
    fn new(
        language: Language,
        bytes: &'a [u8],
        excluded: Option<&'a BTreeSet<(u64, u64)>>,
    ) -> Self {
        Self {
            language,
            bytes,
            excluded,
            tree: None,
            matched_line: 0,
        }
    }

    fn reference(
        &mut self,
        line: u64,
        offset: u64,
        source: Option<&str>,
        matched: Match,
        deadline: Deadline,
    ) -> io::Result<Option<(ByteRange, bool)>> {
        let Some(source) = source else {
            return Ok(None);
        };
        if self.matched_line == line || !whole_name(self.language, source.as_bytes(), matched) {
            return Ok(None);
        }
        let start = offset + matched.start() as u64;
        let end = offset + matched.end() as u64;
        if self
            .excluded
            .is_some_and(|ranges| ranges.contains(&(start, end)))
        {
            return Ok(None);
        }
        let range = ByteRange::new(start, end).map_err(io::Error::other)?;
        let tree = self.tree.get_or_insert_with(|| {
            NavigationSyntax::parse(self.language, self.bytes, deadline.remaining()).ok()
        });
        let code = tree.as_ref().and_then(|tree| tree.code_at(range));
        if code == Some(false) {
            return Ok(None);
        }
        self.matched_line = line;
        Ok(Some((range, code.is_some())))
    }
}

fn eligible_languages(definitions: &DefinitionScan, no_calls: bool) -> BTreeSet<Language> {
    definitions
        .definitions
        .iter()
        .filter(|row| {
            no_calls
                || !matches!(
                    row.symbol.kind,
                    SymbolKind::Function
                        | SymbolKind::Method
                        | SymbolKind::Constructor
                        | SymbolKind::Macro
                        | SymbolKind::Delegate
                )
        })
        .filter_map(|row| row.symbol.language.parse::<Language>().ok())
        .map(family)
        .collect()
}

fn exclusions<'a>(
    definitions: &'a DefinitionScan,
    excluded_calls: &'a [(RelativePath, ByteRange)],
) -> Ranges<'a> {
    let mut excluded = Ranges::new();
    for row in &definitions.definitions {
        if let Some(range) = row.symbol.name_range {
            exclude(&mut excluded, &row.symbol.path, range);
        }
    }
    for (path, range) in excluded_calls {
        exclude(&mut excluded, path, *range);
    }
    excluded
}

fn exclude<'a>(ranges: &mut Ranges<'a>, path: &'a RelativePath, range: ByteRange) {
    ranges
        .entry(path)
        .or_default()
        .insert((range.start(), range.end()));
}

fn whole_name(language: Language, line: &[u8], matched: Match) -> bool {
    family(language) != Language::TypeScript
        || (line.get(matched.end()) != Some(&b'$')
            && matched.start().checked_sub(1).and_then(|i| line.get(i)) != Some(&b'$'))
}

fn family(language: Language) -> Language {
    match language {
        Language::JavaScript => Language::TypeScript,
        other => other,
    }
}

fn cost(
    format: BudgetFormat,
    path: &RelativePath,
    line: u64,
    first: bool,
    new_file: bool,
    add_plain: bool,
) -> usize {
    match format {
        BudgetFormat::Compact => {
            let heading = if first { 100 } else { 0 };
            let plain = if add_plain { 22 } else { 0 };
            let row = if new_file {
                format.text_len(path.as_str()) + digits(line) + 5
            } else {
                digits(line) + 2
            };
            heading + row + plain
        }
        BudgetFormat::Json => 560 + format.text_len(path.as_str()),
        BudgetFormat::Jsonl => 400 + format.text_len(path.as_str()),
    }
}
