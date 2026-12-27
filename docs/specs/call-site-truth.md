# Slice 9 spec: call-site truth from SCIP and callers accuracy

Status: implementation spec. Requirements: PRODUCT.md §7 (direct call graph gate: C#/PHP ≥95% precision, ≥85% recall on independent truth), FR-03 (callers). Development signal only; holdout untouched.

## Goal

Measure Rhumbly `callers` (depth 1) against independent call-site truth derived from the same SCIP indexes as definition truth, then improve precision without promoting certainty (links stay `candidate` unless evidence is explicit).

## A. Truth: call-site queries

Extend `rhumbly eval truth build` (same flags, same SCIP file) to also emit call-site queries into `eval/queries/dev-generated/<id>.jsonl`:

- Callable targets: definitions whose last descriptor is a **method** (`name(disambiguator).`), target string derived exactly as for definitions (`Container.name` / `name`).
- Truth sites for target T: every occurrence in the repo with `symbol_roles & 0x1 == 0` (not a definition) and `symbol_roles & 0x2 == 0` (not an import) whose symbol derives target T; span = occurrence identifier range converted to bytes (same encoding rules, same file checks and exclusion counters, prefixed `call_` in `excluded`).
- Candidates: targets with 1 ≤ sites ≤ 100 (`too_many_call_sites` otherwise). Sample `--per-repo` targets with the same BLAKE3 ordering but domain-separated: `blake3(seed LE || id || 0x00 || "calls" || 0x00 || target)`.
- Query: `{"id":"<id>-calls-<nnn>","kind":"call_sites","target":T,"task":"Find the direct call sites of T","relevant":[sites...],"truth":{...same as definitions},"tags":["generated","scip","references-as-calls"]}`.
- Meta gains `call_candidates`, `call_sampled`. The query-file BLAKE3/count checks cover both kinds.
- Document: SCIP references to a method include non-call uses (method groups, `nameof`, doc references); the truth is "static references to the method symbol", direct targets only (a call through an interface references the interface method, not implementations).

## B. Query kind and metric

- New `Kind::CallSites` (`call_sites`); requires `target`; allowed for generated corpus queries and fixture queries.
- Metrics: `call_site_precision`, `call_site_recall`, `call_site_f1`. A returned span matches if some truth span has the same path and overlapping bytes; a truth span is recalled if some returned span overlaps it. precision = matched returned / returned, recall = recalled truth / truth, F1 from those counts (use the existing `retrieval_ratio` conventions: failed attempts score zero with the expected quantity as denominator; empty/empty is perfect).
- Rhumbly runner: `find_calls` Callers depth 1, `limit` max, collect each link's `site.name_range` (fall back to `site.range`), dedupe, pack with the shared budget.
- Ripgrep: `Unsupported("call-site resolution is structural")` for now.
- Summary breakdowns by kind and language as today.

## C. Improve Rhumbly callers precision (receiver-aware narrowing)

Baseline (dev signal, 185 call-site queries): precision C# 0.32, PHP 0.27, Rust 0.45; recall C# 0.99, PHP 1.00, Rust 0.52. False positives come from (1) self/implicit-this calls linked to same-named members of other types and (2) value receivers (`_validator.ValidateAsync()`, `$logger->debug()`) linked to every same-named method. Narrowing is shared by `callers` and `callees` (one function), never fabricates a link, and falls back to today's name match when evidence is absent.

### C1. Own-type narrowing (query time, no schema change)

For a site whose receiver is `self_like` (Rust `self`/`Self`, C# `this`, PHP `$this`/`self`/`static`), or `none` in C# (implicit `this`), let E be the qualified name of the type (or impl target) that contains the site's enclosing member, and M the enclosing member's own qualified name (for local functions):
- If callable definitions named `name` (same language; PHP case-insensitive) exist with container == M (local function) or container == E, link the site **only** to those.
- Otherwise keep the name-match candidates (the member may be inherited or a free function).
- `super_like` sites exclude definitions whose container == E.
Links narrowed by C1 carry certainty `inferred`, resolution `own_type`, resolver `rhumbly.owntype/1`. Fallback links stay `candidate` / `name_match`.

### C2. Receiver type hints (index time; migration 0004)

The Tree-sitter extractors record, for `expression` receivers, a syntactic receiver type when it is determinable inside the same file:
- C#: receiver identifier `x` or `this.x` resolved to (in order) a parameter `T x` of the enclosing member, a local `T x` / `var x = new T(...)` declared earlier in the enclosing member, a field or property `T x` of the enclosing type; receiver `new T(...)`.
- PHP: `$x` → typed parameter `T $x`, or `$x = new T(...)` earlier in the enclosing function; `$this->x` → typed property `T $x` or promoted constructor parameter of the enclosing class; receiver `new T(...)`.
- Rust: `x` → parameter `x: T` / `&T` / `&mut T`, `let x: T`, or `let x = T::path(...)` / `T { .. }` where `T` is the first path segment and starts uppercase; `self.f` → named field `f: T` of the impl's struct.
- The recorded type is the last path segment with generics, references, `mut`, nullable `?` removed; arrays, tuples, unions, intersections, `dynamic`, `var`, `mixed`, `object`, `self`, `static` record nothing. Bounded: scan only the enclosing member and type; give up past 10,000 nodes.

Schema (migration `0004_receiver_type.sql`):
```sql
ALTER TABLE reference ADD COLUMN receiver_type TEXT
    CHECK (receiver_type IS NULL OR (length(receiver_type) BETWEEN 1 AND 1024 AND receiver = 'expression'));
```
No new index (the column is read alongside rows already fetched by name). Extractor ids bump: `rust/7`, `csharp/6`, `php/7`.

Linking: for a site with receiver type R, if callable definitions named `name` exist whose container's last segment equals R (PHP case-insensitive), link only to those (certainty `inferred`, resolution `receiver_type`, resolver `rhumbly.receivertype/1`); otherwise keep name-match candidates (R may inherit the method or be external). Output JSON gains `receiver_type` on sites (nullable) — additive.

DB audit requirements (db-engineer-auditor, APPROVE with these):
- B1: sanitize in the write path (`reference_write.rs` validate): keep `receiver_type` only when `receiver == Expression` and the text is valid (1..=1024, no NUL/control); otherwise set it to `None`. Never drop the reference or abort the publish. Add `receiver_type` to `ExtractedReference` and the INSERT.
- B2: append `receiver_type` as the **last** column of the reference SELECT blocks (`calls.rs` REFERENCE_ROWS and by_extraction); replace positional offsets in `calls/rows.rs` with named constants; add `receiver_type` to `StoredReference`; add a store round-trip test through both read paths.
- B3: a test that migrates a populated v3 database, re-extracts under the new extractor ids, checks `receiver_type` is populated and old ids are garbage-collected.
- Compare `receiver_type` only in Rust (PHP case-insensitive), never interpolate into SQL.

### Rules

- Never `verified_static`. Never drop a site; only narrow its targets. Ambiguity counts stay name-based and are reported as before.
- Report dev-signal precision/recall before and after per language in the PR. Recall must not fall by more than 2 points per language.
- Docs: update docs/call-sites.md honesty model (new certainty/resolution labels and fallback rules).

### C3. Type hierarchy and extension receivers (migration 0005)

Measured after C1/C2 (dev signal, micro precision): C# 0.394, PHP 0.450, Rust 0.500, recall unchanged. Remaining C#/PHP false positives: receivers whose type is known but inherits the method (C# ~390), receivers whose type is external (`List.Add`, `IServiceCollection.Where`; C# ~210), PHP `parent::` (128), untyped PHP variables (~120, out of scope).

Extraction (Tree-sitter, syntactic only):
- Type symbols (C# class/struct/record/interface; PHP class/interface/trait/enum) record their written base types, last path segment with generics removed: C# `base_list` entries; PHP `extends`, `implements`, and `use Trait;` statements in the class body. At most 64 per type. Rust records none.
- C# methods whose first parameter has the `this` modifier record `extension_receiver`: that parameter's type, normalized the same way.

Schema (migration `0005_type_hierarchy.sql`):
```sql
CREATE TABLE symbol_base (
    extraction_id  INTEGER NOT NULL REFERENCES extraction(id) ON DELETE CASCADE,
    symbol_ordinal INTEGER NOT NULL CHECK (symbol_ordinal >= 0 AND symbol_ordinal < 1048576),
    position       INTEGER NOT NULL CHECK (position >= 0 AND position < 64),
    name           TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 1024),
    PRIMARY KEY (extraction_id, symbol_ordinal, position)
) STRICT, WITHOUT ROWID;
ALTER TABLE symbol ADD COLUMN extension_receiver TEXT
    CHECK (extension_receiver IS NULL OR (length(extension_receiver) BETWEEN 1 AND 1024 AND kind = 'method'));
```
Write-path sanitizing and append-last reads as in B1/B2; base rows are written in the same transaction as their symbol; invariant `symbol_ordinal` refers to an existing symbol of a type kind is enforced in Rust before the write. Extractor ids bump: `csharp/7`, `php/8` (Rust unchanged unless touched).

DB audit requirements for 0005 (db-engineer-auditor; address all):
- D1 bounds: at most 64 bases per type and `MAX_SYMBOL_BASES = 65_536` per extraction. Exceeding either truncates (never aborts) and marks the extraction `Partial` with a skipped counter.
- D2 completeness: a type with more than 64 bases or any invalid base name records **no** bases and makes its extraction `Partial`. The resolver treats a chain as `complete` only if every visited type resolved, came from an `ok` extraction, and had no truncated bases. The extraction status is exposed on the definition rows the resolver reads.
- D3 sanitizing: model bases as `Vec<String>` on `ExtractedSymbol`. Do **not** add the new fields to `valid()`, which drops the whole file. Sanitize after it in `CachedExtraction::new`, like `receiver_type`. `extension_receiver` is kept only when `kind == Method` and the text is valid (1..=1024 chars, no control characters). Bases are kept only on type kinds, invalid names are dropped and duplicates removed. Never drop the symbol. `insert_bases` asserts the written count, as `insert_symbols` does.
- D4 reads: append `extension_receiver` last in both symbol SELECTs (`symbol_rows_query` and `FILE_DEFINITIONS`), read it by column name, and add named constants for the existing positions. Carry it only on `CallDefinition`, not on the public `SymbolCandidate` or the `rhumbly symbol` output. Add a round-trip test through `definitions()` and `file_definitions()`.
- D5 migration test: populate a v4 database, migrate it, re-extract under `csharp/7` and `php/8`, then assert that bases and `extension_receiver` are populated and that old-id extractions are collected together with their `symbol_base` rows. Also assert that the CHECK rejects `extension_receiver` on a non-method.
- No foreign key to `symbol`: it would cost a probe per symbol row on cascade deletes and cannot enforce the kind rule. The Rust-side check stays. No index on `symbol_base(name)`.
- Resolver reads go through one `CallSnapshot` method (`type_bases(extraction_id, ordinal)`) inside `read_calls` (same watchdog and pinned snapshot), memoized per name and per symbol within one call.
- Last-segment matching is over-inclusive (`A.Bar` and `B.Bar` both match `Bar`), never exclusive. Document this in docs/call-sites.md.

Resolution (inside the shared narrowing function):
- `chain(T)`: breadth-first over type names starting at T: look up type symbols named T (same language; PHP case-insensitive; union all matches) and enqueue their bases. Bounds: depth ≤ 8, ≤ 64 type names, guarded by the existing lookup memory/time limits. Record whether T itself resolved to a repo type and whether every visited name resolved (`complete`).
- Definers: callable definitions named `name` whose container's last segment is in the chain; keep only the nearest BFS level that has any (an override in a derived type hides the base definition).
- Own type (self-like / C# implicit this): T = own type E. Definers found → link to them (`inferred`, own_type). None found and E resolved: C# and PHP link to no repo method (the method is inherited from outside the repo or is dynamic), except C# extension methods whose `extension_receiver` is in the chain; Rust keeps today's fallback.
- `super_like`: chain starts at E's bases (E excluded); same rules.
- Receiver type R: T = R. Definers found → link to them (`inferred`, receiver_type). Otherwise, if R did not resolve to a repo type (external) or the chain is complete: C# links only to extension methods whose `extension_receiver` is in the chain (or equals R); PHP links to nothing; Rust keeps today's fallback (trait methods on external types are common).
- A site with no remaining targets is reported like an unresolved site; it is never dropped.
- Resolver labels: `rhumbly.owntype/2`, `rhumbly.receivertype/2`; certainty `inferred` for hierarchy-resolved links.

Report before/after precision and recall per language; recall may fall at most 2 points per language.

### C4. Static type receivers, member value types and receiver chains (migration 0006)

Measured after C3 and the review fixes (dev signal, micro precision): C# 0.551, PHP 0.641, Rust 0.500. Remaining C#/PHP false positives:
- C# static calls written `TypeName.M()` (`EnglishLanguage.GetTranslation(key)`, `HealthMetrics.Create(...)`). These are `expression` receivers with no hint, so they fall back to name matching.
- Member-access chains (`validationResult.Errors.Add`, `Errors.Add`, `$record->datetime->format`).
- Call-result receivers (`$this->getFormatter()->format()`, fluent `.NotNull().WithMessage()`).

Extraction (syntactic, same file, the same conservative rules as C2):
- Receiver *path* hint, replacing the single-type hint for expression receivers. The hint is an encoded chain `head(.member)*`:
  - `head` is either a resolved type name (from C2's local, parameter and field rules) or `@type:Name`. An unbound capitalized C# identifier can become a static head if the file declares that type, or if the binding scan is complete. The scan requires every enclosing type to have no base list, no `partial` modifier and no positional record parameters, and the file to have no `using static` directive. PHP `Name::`-style static class references can also start a chain.
  - Each `.member` is a property, field or parameterless-or-any-arity method access, written `name` or `name()`.
  - At most 4 members. Indexers, `?->` and `?.` are allowed. Anything else (indexing, casts, arithmetic, generic method calls with explicit type arguments) records no hint.
- Member value types on C# and PHP symbols: fields and properties record their declared type, and methods record their declared return type. Each is normalized like receiver types (last segment, generics stripped, nullable `?` and reference `&` removed). Nothing is recorded for `void`, `var`, `dynamic`, `mixed`, `object`, `self`, `static`, unions, arrays and tuples, `Task`, `ValueTask`, `IEnumerable` wrappers and type parameters. PHP uses declared property, parameter and return types only, never docblocks.
- Schema 0006 (`0006_value_types.sql`, DB audit applied):
```sql
ALTER TABLE reference ADD COLUMN receiver_path TEXT
    CHECK (receiver_path IS NULL OR (length(receiver_path) BETWEEN 1 AND 1024 AND receiver = 'expression'));
ALTER TABLE symbol ADD COLUMN value_type TEXT
    CHECK (value_type IS NULL OR (length(value_type) BETWEEN 1 AND 1024
           AND kind IN ('field','property','method','function','constant','static')));
```
  `reference.receiver_type` keeps its meaning (single type hint) and its JSON field is unchanged; the chain lives only in `receiver_path` (not emitted in JSON). A chain with zero members is just `receiver_type`. Extractor ids bump (csharp, php; Rust only if its output changes).
- Scope: chains and `@type:` heads are C# and PHP only (PHP `Name::m()` is already a `path` receiver with qualifier). Rust records no `value_type` and no `receiver_path` in this step.
- DB audit requirements (0006): E1 separate `receiver_path` column as above; any decode failure → fall back to `receiver_type`, then to Name — never exclusion. E2 write-time grammar in `reference_write::validate` via ONE shared decoder module (write + read): split on `.` into 1 head + ≤ 4 members; each component non-empty, ≤ 128 chars, none of `.`, `(`, `)`, `:`, `@`, whitespace, control — except head may be exactly `@type:` + component and a member may end with a single `()`; otherwise `receiver_path = None` (never drop the reference, never mark Partial). E3 `value_type` sanitized next to `symbol_bases::sanitize` (not in `valid()`): kept only for the kinds in the CHECK, valid name, none of `.`, `\`, `::`, `<`, `>`, `?`, `&`, `(`, `)`, `,`, `|`, `[`, `]`, whitespace; sentinel names (void, var, dynamic, mixed, object, self, static, Task, ValueTask, IEnumerable, ...) rejected; failure → None. Normalization order: strip generics, then last segment, then `?`/`&`. E4 append-last reads by column name in both symbol SELECTs and all reference SELECTs; carry `value_type` only on `CallDefinition`; include both new fields in adapter retained-byte accounting; round-trip tests. E5 a member lookup that hits a row cap or reads a `partial` extraction makes the chain uncertain → Name fallback. E6 migration test from a populated v5 DB with re-extraction; CHECK rejection tests; sanitizer unit tests; PHP property names compared case-sensitively, methods/classes case-insensitively.

Resolution (in the shared narrowing):
- `@type:Name`: look up repo types named `Name`. If any exist, R = Name and the C3 receiver rules apply. If none exist, the name may be a property or an external type: fall back to Name-match candidates (never abstain).
- Chain: start with the type T from the head, then for each member find its definers in `chain(T)` (nearest level). All definers must agree on a single `value_type` V, and then T = V. A missing, ambiguous or external intermediate step falls back to Name-match candidates. Apply the C3 direct receiver rule to the final T, including when that type is external.
- Certainty `inferred` with resolver `rhumbly.receivertype/3` for chain-resolved links. Every bound from C3 applies, plus at most 4 member lookups per site, memoized.

Report before and after precision and recall per language. Recall may fall at most 2 points per language. Document the limits.

### C5. Hierarchy-verified static heads, qualified PHP types and generic steps (no migration)

Measured after the C4 review fixes (dev signal, micro precision/recall): C# 0.583/0.992, PHP 0.669/0.995, Rust 0.500/0.526. The largest remaining false-positive groups on the dev corpus (holdout untouched) are:
- C# `TypeName.M()` inside a type that has a base list (`LanguageManager : ILanguageManager` calling `EnglishLanguage.GetTranslation(key)`). The C4 fix suppresses these heads because the adapter cannot see inherited members.
- PHP property chains through promoted constructor properties, such as `$record->datetime->format()`.
- C# chains with explicit type arguments or null-forgiving `!` (`Policy<int>.Handle<E>().FallbackAsync(...)`, `registry.GetOrAddPipeline<T>(...)`, `_source!.Dispose()`).

**C5.1 Hierarchy-verified static heads (C#).**
- Extraction: when the binding scan of C4 is incomplete *only* because an enclosing type has a base list, emit the head `@scoped:Name`. Any `partial` enclosing type or enclosing positional record suppresses static heads. A class primary-constructor parameter can be in scope across partial declarations, while inheritance does not expose it as a member.
- A file with `using static` emits no static heads, including for types declared in that file. Rhumbly does not see `global using static` directives in other files or MSBuild `<Using Static>` declarations.
- Record classes and record structs emit property symbols for positional parameters, with their declared `value_type` when supported. Class primary-constructor parameters do not emit property symbols.
- Resolution: `@scoped:Name` behaves like `@type:Name` only if, for every enclosing type E of the call's enclosing definition (`owners.enclosing_types`):
  - `chain(E)` (C3) is complete, with every base a resolved repo type, no external or unresolved level and no capped lookup;
  - no level of `chain(E)`, and no other declaration of E (partial), declares a member named `Name` of any kind.
  Otherwise the reference falls back to Name-match candidates. The verdict is memoized per (enclosing type, Name) up to the cache cap. The C3 limits apply to every check.
- The grammar adds exactly one head form, `@scoped:` + component, in the shared decoder. Write-time validation, read-time fallback and E1 apply unchanged. This needs no schema change: `receiver_path` stays TEXT with its length CHECK.

**C5.2 Qualified and promoted PHP types.**
- C2 receiver hints and C4 member value types already normalize qualified PHP declarations to the last namespace segment. For example, `\DateTimeInterface` supplies `DateTimeInterface` and `?\Foo\Bar` supplies `Bar`. A union supplies no type.
- Promoted constructor properties, including by-reference promotions, record `value_type` using the same rules as declared properties.
- A PHP property declared directly on the resolved receiver type (level 0) can supply a member value type when an ancestor is external or unresolved. The level-0 declarations must agree on a usable value type. A cap, partial extraction, disagreement, or an inherited or absent property in that incomplete hierarchy preserves Name-match candidates.
- An external final type uses the C3 direct rule. A last segment that matches a repo type is treated as that repo type, which is the same name-keyed rule C2 already applies to unqualified names (documented limit: namespaces are not compared).

**C5.3 Generic steps and `!` (C#).**
- A generic method call with explicit type arguments (`M<T>(...)`) is a path member named `M()`; the type arguments are dropped. The callee itself may be generic (`x.M<T>()`), which removes the C4 `allow_path = false` rule for generic callees.
- A generic type head (`Policy<int>.Handle<E>()`) uses the head name with its type arguments dropped (`@type:Policy` or `@scoped:Policy`).
- The postfix null-forgiving operator (`expr!`) is transparent in paths, like parentheses.
- A member whose value type is a type parameter or a sentinel stops the chain with a Name fallback, as before.

Rules common to C5:
- Links stay `inferred`. Chain links keep `rhumbly.receivertype/3`; static links from a verified `@scoped:` head use `rhumbly.receivertype/4`.
- Extractor ids bump for C# and PHP.
- Report before and after precision and recall per language on the dev corpus. Recall may fall at most 2 points per language.
- Tests: an inherited property, including a positional record property named `Name`, preserves Name candidates; a complete repo hierarchy narrows an unshadowed head and an external base preserves candidates; a partial enclosing type emits no static head, including when a nested type named `Name` is declared in another partial declaration; positional records emit properties with value types; qualified and promoted PHP types; a PHP property with an external ancestor narrows at level 0 and falls back when inherited; `M<T>()` chains and conflicting generic and non-generic return types; `x!.M()`; decoder round-trip including `@scoped:`.

### C6. Overload discrimination by argument count (migration 0007)

Measured after C5 (dev signal, micro precision/recall): C# 0.699/0.992, PHP 0.669/0.995, Rust 0.500/0.526.

A large remaining C# group is calls that reach a *sibling overload*. For example, Polly declares every `FallbackAsync` overload in one class, `AsyncFallbackSyntax`. SCIP truth identifies each overload separately, but Rhumbly links every call to every same-named method of the narrowed type. The number of arguments at a call site separates many overloads without any type inference.

Extraction (syntactic):
- Callable symbols (`method`, `function`, and C# constructors when extracted) record:
  - `param_min`: the required parameters;
  - `param_max`: all parameters, or NULL when the last parameter is variadic (C# `params`, PHP `...$x`).
- A parameter with a written default value counts toward the max only. C# parameter lists containing `__arglist` or a parameter attribute leave both bounds unknown.
- A C# extension method records its counts *including* the `this` parameter; the resolver subtracts it for instance-form calls.
- Rust records nothing.
- Each call reference records `argument_count`, the number of syntactic arguments, or NULL when the count cannot be used for filtering. That covers PHP argument unpacking (`...$args`), C# named arguments or `__arglist`, and any argument-list parse error.

Schema 0007 (`0007_arity.sql`, subject to the DB audit):
```sql
ALTER TABLE symbol ADD COLUMN param_min INTEGER
    CHECK (param_min IS NULL OR (param_min BETWEEN 0 AND 255 AND kind IN ('method','function','constructor')));
ALTER TABLE symbol ADD COLUMN param_max INTEGER
    CHECK (param_max IS NULL OR (param_min IS NOT NULL AND param_max BETWEEN param_min AND 255));
ALTER TABLE reference ADD COLUMN argument_count INTEGER
    CHECK (argument_count IS NULL OR argument_count BETWEEN 0 AND 255);
```
- NULL means unknown or unbounded.
- Values outside the CHECK range are set to NULL at write time, never dropped.
- Extractor ids bump for C# and PHP.

Resolution: a post-filter on the candidate targets that the shared narrowing already chose. It never adds a target and never changes certainty.
- It applies only when `argument_count` and the target's `param_min` are both known.
- **C#.** A target is kept if `param_min ≤ n ≤ param_max`; a NULL max means unbounded. For an extension method:
  - instance-form calls (a receiver is present) use `n + 1`;
  - unqualified or `Type.M(...)` calls accept either `n` or `n + 1`.
- **PHP.** A target is kept if `n ≥ param_min`. PHP accepts extra arguments, so the max is never enforced. Methods named `__call` and `__callStatic` disable the filter for their class.
- If the filter removes every candidate, the result is an empty link set. The call cannot reach any repo overload by arity. This holds only when every removed candidate had known counts; any unknown count keeps that candidate.
- **Named and optional arguments (C#).** Calls with named arguments skip arity filtering. Parameter attributes can affect the required count, so attributed declarations also skip arity filtering.
- **Documented limits.** Arity covers direct callable declarations. Delegate dispatch, method-group binding such as `list.Select(M)`, C# `dynamic` receivers, and Rust are outside arity resolution.

DB audit requirements (0007):
- **E1.** Keep the CHECKs as written. `constructor` is an existing `SymbolKind`. The SQL comments document that a NULL `param_min` means unknown and a NULL `param_max` means unbounded.
- **E2.** One write-time sanitizer, next to `symbol_bases::sanitize`, that never drops a symbol. Apply in order:
  1. A kind other than method, function or constructor sets both values to None.
  2. A min that is None or above 255 sets both to None.
  3. A max below the min sets both to None.
  4. A max above 255 sets the max alone to None.
  - An `argument_count` above 255 becomes None. Never clamp it down.
  - Rust arity is always None.
- **E3.** If `sanitize` drops an `extension_receiver`, it also nulls both counts, because those counts include `this`.
- **E4.** Decoding happens on read:
  - Append the columns last and read them by name.
  - `decode_arity` and `decode_argument_count` return None for negative, above-255, non-integer or inconsistent values. Missing columns return an error. A NULL min forces the max to None.
  - The fields are carried only on `CallDefinition` and `StoredReference`. They are not added to `SymbolCandidate` or JSON.
- **E5.** The extractor ids bump for C# and PHP, and Rust is unchanged. A comment on retained bytes notes that the new fields are fixed-size.
- **E6.** Tests:
  - a migration from a populated v6 database whose legacy rows read back as None, which means no filtering;
  - re-extraction with old-id garbage collection;
  - raw-INSERT CHECK rejections;
  - one clamp test per E2 and E3 rule;
  - round trips through every read path;
  - decode robustness;
  - `SCHEMA_VERSION` set to 7.
- **E7.** Resolver precision:
  - A candidate is *known* when its `param_min` is Some and the reference's `argument_count` is Some.
  - Matched known candidates are kept, unknown ones are always kept, and the result is empty only when every candidate is known and none matches.
  - The PHP `__call`/`__callStatic` check is a definer lookup in the same hierarchy chain, including used traits, counted against the existing lookup caps. A cap hit or an incomplete chain, including an unresolved trait, means no filtering.
  - A C# call with any named argument records a NULL `argument_count` and preserves every candidate selected by receiver narrowing.

Report before and after precision and recall per language, and the number of sites filtered to empty. Recall may fall at most 0.5 points per language, because an arity filter that is wrong is a bug. Tests cover:
- each rule above;
- extension instance and static forms;
- PHP defaults and variadics;
- unpacking leading to NULL;
- migration from a populated v6 database;
- CHECK rejections;
- write-time clamping.

### C7. Generic arity in C# type identity (migration 0008)

Measured after C6 (dev signal, micro precision/recall): C# 0.720/0.992, PHP 0.669/0.995, Rust 0.500/0.526.

The largest remaining C# group comes from Polly. The repo declares both `PolicyBuilder` and `PolicyBuilder<TResult>`, and the extension overloads of `FallbackAsync` and `AdvancedCircuitBreakerAsync` are split by which one they extend. Rhumbly drops generic arguments everywhere, so the two types share one key. Every call through either builder therefore links to the overloads of both.

Extraction (C# only; PHP has no generics, and Rust cannot declare two same-named types in one scope):
- Type symbols (class, struct, interface, record, delegate) record `type_arity`, the number of type parameters (0 when there are none).
- Every C# *type-name hint* carries its arity as a CLR-style suffix `` `N ``:
  - `receiver_type`, `value_type` and `extension_receiver`;
  - `symbol_base.name`;
  - the head and type components of `receiver_path`.
  - `PolicyBuilder<TResult>` encodes as `` PolicyBuilder`1 ``. A non-generic written type encodes as `` PolicyBuilder`0 ``.
  - A hint with no suffix means the arity is unknown. That covers rows from older extractors, and PHP and Rust.
- `` `N `` is part of the shared type-name grammar. N is 0–63; anything else is invalid and is dropped at write time like any malformed name.

Schema 0008 (`0008_type_arity.sql`, subject to the DB audit):
```sql
ALTER TABLE symbol ADD COLUMN type_arity INTEGER
    CHECK (type_arity IS NULL OR (type_arity BETWEEN 0 AND 63
           AND kind IN ('class','struct','interface','record','delegate','enum')));
```
The hint columns keep their TEXT types and length CHECKs. If an existing CHECK or sanitizer rejects the backtick, it is updated in the same migration or sanitizer change.

Resolution:
- Lookups keep using the bare name. A hint with a known arity N keeps only the repo types whose `type_arity` is N or NULL; NULL means unknown, so the type is kept.
- The filter applies wherever a type name is resolved:
  - C2/C3 receiver types and hierarchy levels;
  - C3 extension receivers;
  - C4 value types and chain steps;
  - C5 static and scoped heads, where the arity comes from the written head (`Policy<int>` is `` `1 ``).
- If filtering by arity leaves no repo type, the type is external. The existing external-type rules apply.
- Arity never promotes certainty. A link resolved through an arity-filtered type stays `inferred`, with the same resolver ids.

DB audit requirements (0008):
- **E1 (blocking).** `valid_value_type` strips a valid suffix, then applies the identifier and sentinel checks to the bare name. `` Task`0 `` is still a sentinel.
- **E2.** One shared grammar in `rhumbly_core::receiver_path`, made of `split_arity`, `with_arity` and `valid_type_hint`.
  - The suffix is exactly one trailing `` `digits ``, with no leading zeros, a value of 0–63, and a non-empty base that contains no other backtick.
  - It is used by the `receiver_type` check, `valid_name` (extension receiver and bases), `valid_value_type`, the path head, and the resolver.
  - Path *members* reject a backtick.
  - `*` (any extension receiver) stays valid with no suffix.
- **E3.** A malformed suffix is *stripped*, which makes the arity unknown. The name and the base list are never dropped. Base dedup keys keep the suffix.
- **E4.** The C# extractor id bumps.
- **E5.** A NULL `type_arity` means unknown, and so does a hint with no suffix. A repo type is filtered out only when both arities are known and differ. Tests cover all four combinations. PHP and Rust never get suffixes, and their `type_arity` stays NULL.
- **E6.** The `type_arity` sanitizer sits next to `sanitize_arity`. It returns None for a non-C# language, a non-type kind, or a value above 63. It never drops a symbol or clamps a value.
- **E7.** On read:
  - `decode_type_arity` reads the column by name. Bad values decode to None; a missing column is an error.
  - `type_arity` is carried on `SymbolRow` and `CallDefinition`, and is appended to `FILE_DEFINITIONS`, `REFERENCE_ROWS`, `symbol_rows_query` and the enclosing decode.
  - Hints are split on read. A malformed stored hint degrades to its bare name.
  - Hierarchy keys and `type_bases` use the bare name plus a separate arity.
  - Owner types for C5 heads use the owner's `type_arity`, or the spec states that it is not applied.
- **E8.** The CHECK kind list adds `'enum'`; a C# enum always has arity 0. 0001–0007 are not edited. `SCHEMA_VERSION` is 8.
- **E9.** Tests:
  - v7 migration with legacy hints, where nothing is filtered;
  - CHECK rejections for 64, -1 and a non-type kind;
  - suffixed hints accepted in all five columns;
  - sanitizer cases (`` `64 ``, `` `01 ``, a bare backtick, `` Foo` ``, PHP and Rust suffixes, a sentinel with a suffix);
  - round trips through every read path;
  - a path round trip with a suffixed head and a rejected suffixed member;
  - re-extraction with old-id garbage collection.
- **Review rules.**
  - A level resolves only when the arity-filtered lookup found a repo type; definers whose container did not resolve at a known arity are skipped, so `Foo<int, int>` is external when only `Foo<T>` exists.
  - A base name reached at two different known arities widens to unknown arity and is walked again, so the bases of every arity are visited; the chain is not marked `uncertain` for it.
  - A malformed suffix on a path head is stripped like any hint; the path is kept. PHP and Rust path heads lose any suffix at write time.
  - Enclosing-type lookups (`scope_clear`, `outward`) pass no arity on purpose (E7).
- **Rules.**
  - `type_arity` counts the declaration's own type parameters; a nested type inside `Outer<T>` is `` `0 ``.
  - `typeof(Foo<>)`, type parameters and `var` get no suffix.
  - Aliases (`using PB = X<int>`) are not resolved, which is a documented limit, as are type parameters named like repo types.
  - The report counts the sites that become external through arity.

Report before and after precision and recall per language. Recall may fall at most 0.5 points. Tests:
- `PolicyBuilder` vs `PolicyBuilder<TResult>` extension overloads;
- hierarchy through a generic base;
- a value-type chain through a generic member;
- legacy hints with no suffix are not filtered;
- a CHECK rejection;
- migration from a populated v7 database;
- encode/parse round-trips.

### C8. Locals from initializer paths and fully qualified PHP global types (no migration)

Measured after C7 (dev signal, micro precision/recall): C# 0.786/0.992, PHP 0.669/0.995, Rust 0.500/0.526. The largest remaining groups on the dev corpus (holdout untouched) are:
- **PHP: 66 false positives on Monolog's `$record->datetime->format(...)` and `$date->format(...)`.** The declared types are written fully qualified, as `\DateTimeImmutable` and `\DateTimeInterface`. The repo declares `Monolog\DateTimeImmutable`, and short-name matching treats the global type as that repo type.
- **C# and PHP locals assigned from a call or member path.** Examples: `var registration = token.Register(...)`, `$handler = $this->getHandler()`, `$logger = $this->getLogger()`. C2 types a local only from `new T` or a declared type.

**C8.1 Fully qualified PHP global names.**
- A PHP type spelled with a leading `\` and a single segment (`\DateTimeImmutable`) names the global namespace.
- The extractor keeps that information as a hint prefix. The shared grammar gets one marker for it, defined next to the arity suffix and validated the same way.
- The resolver matches such a hint only against repo types declared in the global namespace, meaning PHP types with no enclosing namespace. If there are none, the type is external and the C3 direct rule applies.
- Before coding, the implementer confirms the actual cause on the two Monolog sites with a failing test. That covers the promoted property `LogRecord::$datetime` and `NormalizerFormatter::formatDate(\DateTimeInterface $date)`. If the cause differs, the implementer stops and reports.
- Multi-segment qualified names (`\A\B`) and `use` imports stay on short-name matching, which is a documented limit. Full namespace resolution is out of scope.
- Base names carry no global marker: `extends \Foo` stays a short-name base. A backslash in a C# or Rust hint is invalid and drops the hint; a malformed PHP marker is stripped to the last segment.
- Member definers carry the arity of their declaring type (read from the parent row, no schema change). A level whose arity is known keeps only definers whose declaring type has the same or an unknown arity, so `Policy.Handle<E>()` and `Policy<T>.Handle<E>()` are not conflated.

**C8.2 Locals from initializer paths (C# and PHP).**
- A local whose single initializer is a receiver path records that path, extended by the initializer's final member, as its binding. Examples:
  - C#: `var x = a.B.C()` with no later assignment to `x` in the same body.
  - PHP: `$x = $this->m()` that is the only assignment to `$x` in the function.
- A call on that local then uses the combined path: `x.D()` is resolved as `a.B.C().D`. The combined path stays within `MAX_PATH_MEMBERS`; anything longer records no hint.
- The binding rules are the C2 rules. Any rebinding form the scan does not model, any second assignment, or a conditional, compound or by-reference assignment records nothing. C# `out var`, pattern variables and `using var` declarations follow the same rules as C2.
- A PHP initializer must be an unconditional plain statement: `$x = <expr>;` as a statement of a block that holds the use and precedes it, in that block or an enclosing one. Beyond the C2 rules, a PHP binding is disqualified by a by-reference `foreach` variable, by a bare `$x` passed as a call argument between the assignment and the use (also for `$x = new T`), and by `$$name`, `extract`, `parse_str`, `eval`, `include` or `require` anywhere in the function body.
- Resolution is unchanged: the chain resolver of C4/C5/C7 resolves the combined path.

Rules common to C8:
- Links stay `inferred` with their existing resolver ids.
- Extractor ids bump for C# and PHP.
- Report before and after precision and recall per language. Recall may fall at most 0.5 points per language.
- Tests:
  - both Monolog sites;
  - a global-namespace repo type that does match;
  - `var` and PHP locals from calls and member paths;
  - a second assignment records nothing;
  - a path that would exceed the cap records nothing;
  - a conditional assignment records nothing;
  - a by-reference `&` assignment records nothing.

### C9. Declared types of C# lambda parameters (no migration)

An explicit parameter of a lambda or anonymous method was treated as untyped, so `typed.M()` inside `(Foo typed) => typed.M()` kept every same-named method. The parameter already hid outer bindings.

- A parameter with a declared type is recorded with the same hint rules as a method parameter, including the arity suffix. `dynamic`, aliases, and any type the existing hint grammar rejects stay untyped.
- An implicit parameter (`x => x.M()` or `(x) => x.M()`) stays untyped and still hides outer bindings of that name.
- PHP property and `instanceof` calls, other `var` forms, and Rust macros and traits are unchanged.
- The C# extractor id bumps to `rhumbly.treesitter.csharp/18`. Links stay `inferred` with the existing resolver ids. No schema change.
- This section does not record a new dev-corpus precision number. A later dev-signal run may, and it must not use the holdout.

Tests: an explicit lambda parameter records its type; an implicit parameter records nothing and does not use a field of the same name; an anonymous-method parameter records its type; an enclosing parameter seen from inside the lambda still records its type.

### C9.2 PHP `instanceof` (no migration)

An untyped PHP variable inside `if ($x instanceof T)` kept every method named by the call.

- The condition is exactly `$x instanceof T`, or the same check in `elseif`. The call is in that branch body. `T` is one type name. A leading `\T` keeps the global-namespace marker.
- `$x` has no declared parameter type and no earlier assignment. `$this` is not included. An `else` body, a negated check, and a condition combined with another expression record nothing. A `use` alias records nothing.
- When `T` defines the method, the call narrows to that definer and stays `inferred` with `rhumbly.receivertype/2`. When `T` does not define it, the name matches stay, because the value may be a subclass.
- The PHP extractor id bumps to `rhumbly.treesitter.php/15`. No schema change. No new dev-corpus precision number. The holdout stays untouched.

### C9.3 Untyped PHP properties assigned in the constructor (no migration)

`$this->clock->format()` kept every `format` when `clock` had no declared type, even if the constructor stored a `Clock` there.

- The property is declared on the class or anonymous class and has no type and no default. The class body has no `use` trait.
- The only write of `$this->clock` in that class is one plain `$this->clock = <right>;` statement of the `__construct` body. A second write, a conditional, a compound assignment, or a by-reference assignment records nothing.
- `<right>` is `new Type` or a constructor parameter with a declared type. The type uses the existing value-type rules, including the global-namespace marker. A union, an alias, and a rejected type record nothing.
- A promoted property, a trait property, a property default, `unset`, and `list()` or `[]` writes are unchanged.
- The PHP extractor id bumps to `rhumbly.treesitter.php/16`. Links stay `inferred` with `rhumbly.receivertype/3`. No schema change. No new dev-corpus precision number. The holdout stays untouched.

Tests: a constructor parameter and `new Type` narrow `$this->clock->format()` and `$owner->clock->format()`; `\DateTimeImmutable` does not match a namespaced `DateTimeImmutable`; a second write, a conditional, `??=`, `=&`, a trait `use`, a default, a union, and an alias keep name matches.

### C9.4 C# `var` locals from a cast or `as` (no migration)

`var clock = (Clock)value` and `var clock = value as Clock` kept every `Format`, even though the initializer names `Clock`. `var clock = new Clock()` was already typed.

- The initializer, after parentheses and a postfix `!`, is `(Type)expr` or `expr as Type`. The type uses the existing hint rules, including the arity suffix. A later assignment does not clear it: the variable's type stays the inferred type, as it would for a declared local.
- `dynamic`, an alias, an array, a pointer cast, and a type parameter stay untyped.
- `foreach`, `out var`, patterns, `await`, and a bare `var plain = service` stay untyped.
- The C# extractor id bumps to `rhumbly.treesitter.csharp/19`. Links stay `inferred` with `rhumbly.receivertype/2`. No schema change. No new dev-corpus precision number. The holdout stays untouched.

Tests: a cast, `as`, parentheses, `!`, and `Clock?` narrow to `Clock.Format`; a generic cast keeps the arity suffix; an alias, `dynamic`, an array cast, and a type parameter keep name matches.

### C9.5 Rust `dyn Trait` and `impl Trait` receivers (no migration)

`value.format()` kept every `format` when `value` was `&dyn Formatter` or `impl Formatter`. The trait name was not a receiver hint.

- A reference, `dyn`, and `impl` unwrap to one trait name. `Formatter`, `dyn Formatter`, `&mut dyn Formatter`, `impl Formatter`, and `impl for<'a> Formatter` record `Formatter`.
- A bound with `+`, a type parameter, and a wrapper (`Box`, `Rc`, `Arc`, and the existing wrapper list) record nothing.
- When the trait defines the method, the call narrows to that definer and stays `inferred` with `rhumbly.receivertype/1`. When it does not, name matches stay.
- Calls inside macro arguments stay unparsed. The Rust extractor id bumps to `rhumbly.treesitter.rust/9`. No schema change. No new dev-corpus precision number. The holdout stays untouched.

Tests: `&dyn Formatter`, `&mut dyn Formatter`, `impl Formatter`, `impl for<'a> Formatter`, and `&dyn Boxer<u8>` narrow to the trait method; `impl Formatter + Second`, and a type parameter `T: Formatter`, keep name matches.

### C9.6 Rust macro invocations (no migration)

`demo!()` was not a call site, so a `macro_rules` named `demo` had no callers from its invocations.

- `name!(...)`, `name![...]`, and `name! { ... }` are calls to `name`. `path::name!(...)` keeps the path qualifier. The reference kind is `macro_call`.
- The call links only to macro definitions, inferred, with `rhumbly.macro/1`. A function of the same name is not a target. No repo macro leaves the call with no target.
- Tokens inside the invocation are not parsed. `demo!(inner())` does not record `inner`.
- The Rust extractor id bumps to `rhumbly.treesitter.rust/10`. No schema change. No new dev-corpus precision number. The holdout stays untouched.

Tests: `demo!()` links to the macro and not to `fn demo`; `helper::demo!()` does not link to a macro outside `helper`; `demo!(inner())` records no call to `inner`.

### C9.7 Declared types of C# foreach, out, catch, and is bindings (no migration)

`foreach (Clock item in items)`, `out Clock item`, `catch (Clock item)`, and `value is Clock item` kept every `Format`. The binding already hid outer names, and its declared type was ignored.

- The declared type is recorded with the same hint rules as a local. `var`, `dynamic`, an alias, and a type parameter stay untyped.
- A tuple pattern stays untyped. `await` and a bare `var plain = service` stay untyped.
- The C# extractor id bumps to `rhumbly.treesitter.csharp/20`. Links stay `inferred` with `rhumbly.receivertype/2`. No schema change. No new dev-corpus precision number. The holdout stays untouched.

Tests: a typed foreach, `out`, catch, and `is` pattern narrow to `Clock.Format`; `foreach (var item in ...)` keeps name matches.

### Rust macro argument expressions and C# awaited receivers (no migration)

- Rust reparses a bounded macro payload as an expression list. This extends C9.6 to ordinary calls and nested macro invocations within the list. Spans refer to the original source, and lookup keeps the usual candidate or inferred certainty. A failed parse supplies no argument sites.
- C# awaits a written `Task<T>` or `ValueTask<T>` receiver or member value using its result type. Only an awaited member step can use a stored task result. An unresolved await keeps name matches, and an awaited `var` initializer follows the existing single-binding rule. A `foreach` local becomes visible in the loop body after evaluating the collection expression.
- Extractor ids are `rhumbly.treesitter.rust/11` and `rhumbly.treesitter.csharp/21`. Both changes use schema 8.

### PHP static calls and unknown receivers (schema 12)

`Post::find()` was a `candidate` name match like any other call, `callees` listed every `find`, and `$class::find()` or `Vendor::make()->find()` linked to whichever class declares the name.

- The extractor resolves the class written before `::` through the file's namespace and `use` imports, by PHP's rules for class names. `reference.receiver_class` stores the full name with `\` between segments, up to 1,024 bytes, for PHP calls with a `path` receiver, and for a chain the class of the static call it starts from. NULL means not recorded: other languages, `self`, `static` and `parent`, a file whose imports could not all be read, and rows from older extractors. `qualifier` keeps the written spelling.
- The call links to the method that class declares (`inferred`, `rhumbly.receivertype/2`). A method found through the hierarchy walk is a `candidate`, because bases are matched by short name. A declared class with neither links to nothing. When other classes share its short name, their bases cannot be told apart, so the call counts as unlinked. A base written as an import alias keeps the alias as its name, so a method inherited through it is not found.
- When the index does not declare the full name, such as a class alias made at run time, the call keeps `candidate` matches in a container of that short name.
- The receiver path `@unknown` marks a class chosen at run time (`$class::m()`, `(new $class)->m()`, a local bound once to either) and a chain from a static call that has no path, because its class is an import alias or it has more than 4 members. It links to nothing unless the chain starts from an indexed class, which keeps the name matches. A chain that starts from a class outside the index links to nothing. A variable inside an `instanceof` check that is also assigned keeps its name matches. A variable bound once to `Name::class`, a string or `$this` is not a run-time class.
- `callers` and `path` count such calls in `unlinked_calls` with up to 3 locations. `impact` adds the uncertainty `unknown_receiver_calls`.
- An untyped `$value->m()`, a call on a function result, and a chain whose class is indexed keep their name matches.
- Migration 0012 adds the column with a CHECK and no index, because it is only read with rows found by name. The PHP extractor id bumps to `rhumbly.treesitter.php/18`. No new dev-corpus precision number. The holdout stays untouched.

### Laravel container calls

`app(InventoryService::class)->postSale()` was a name match, although the call names its class.

- The first positional argument must be `T::class` with a written class name. `app` is a function; `resolve` is not used, because projects often define a function of that name. `make` and `makeWith` need the receiver `app()`, `$app`, `$this->app` or the scope `App`. A string, a variable, `self::class`, a named or a spread argument gives no type.
- `$x = app(T::class)` types `$x` by the rules of `$x = new T`.
- The type is the one that the container documents for the call. A binding may return a subclass, as with a declared parameter type, so links stay `inferred` with `rhumbly.receivertype/2`.
- The PHP extractor id bumps to `rhumbly.treesitter.php/20`. No new dev-corpus precision number. The holdout stays untouched.

### Plain calls to functions in the same file or Go package (schema 13)

A plain call (`receiver = 'none'`, `kind = 'call'`) previously linked by name (`candidate`, `name_match`) to every matching definition across the repository, even when the call's own file defined the function.

- One lexical pre-pass per file collects each bound name with the range where it is visible. It walks without recursion, because the input is untrusted. One allowance of 4,000,000 steps covers the walk and every later comparison. `docs/call-sites.md` lists what leaves a call unproven.
- `reference.plain_scope` (migration 0013, nullable, only for a `call` with `receiver = 'none'`) stores `file` when the innermost scope that binds the name holds one binding, a function, and the file has no second function of that name. It stores `package` (Go) when the file does not bind the name, has no dot import and is not an external `_test` package. A call in a Rust macro resolves at the macro, and only when nothing inside the macro can bind the name.
- Both search (`callers`, `callees`, `path`, `architecture`) and the graph projection (`crates/graph/src/project/calls.rs`) share `PlainScope::reaches(call, definition)`: equal paths for `file`; same directory for `package`, where a non-`_test.go` call never reaches a `_test.go` file and `package` requires that the function is the only package-level declaration of the name in the directory, of any kind.
- Links narrow to the single matching `SymbolKind::Function` with certainty `inferred`, resolution `same_file` or `same_package`, and resolver `rhumbly.plaincall/1`. Any other match count (0 or >1), a capped or incomplete definition scan, or historical/unpublished rows fall back to `candidate` / `name_match`.
- C# plain calls are excluded (still handled by `own_type` / `rhumbly.owntype/2`, extractor id `rhumbly.treesitter.csharp/23` unchanged). Class and constructor calls (`new Foo()`, Python `Foo()`) remain unchanged.
- Extractor ids bump to `rhumbly.treesitter.rust/13`, `rhumbly.treesitter.php/19`, `rhumbly.treesitter.typescript/3`, `rhumbly.treesitter.javascript/3`, `rhumbly.treesitter.python/3`, and `rhumbly.treesitter.go/3`. No new dev-corpus precision number. The holdout stays untouched.

### Names bound by imports (schema 14)

Stage 1 extracts and stores per-file import/export name bindings and call-site import ordinals for TypeScript (including TSX), JavaScript and Python. Query resolution and CLI output are unchanged in this stage.

- `import_name` (migration 0014, `STRICT, WITHOUT ROWID`, primary key `(extraction_id, ordinal)`, capped at 4,096 rows per extraction) stores the import bindings in source order and the exports of the file with `local` (name bound in the file, nullable, never `'*'`), `exported` (offered name, `'*'` for `export * from`, nullable), `imported` (name in the module or `'*'` for the module itself), `module` (specifier as written, nullable for exports of file-local names), and canonical byte range (`start_byte`, `end_byte`) covering the specifier or declared name.
- `extraction.import_names_complete` (0 or 1, default 0) is 1 only when every import and export of the file is represented in `import_name`. Type-only TypeScript imports/exports and anonymous/expression `export default` emit no row while keeping `import_names_complete = 1`. Empty specifiers, string-literal import/export names, syntax errors, unsupported CommonJS writes to `exports`/`module.exports`, `from x import *`, text above 1,024 bytes or with NUL, and files exceeding 4,096 rows emit no row for the unrepresented construct and set `import_names_complete = 0`.
- `reference.import_ordinal` (nullable, only for `kind = 'call'`, `receiver IN ('none', 'expression')`, `plain_scope IS NULL`) stores the `import_name` ordinal proven by the per-file lexical scope pass for `f()` or `u.f()` (including optional chaining `u?.f()` and Python full dotted `a.b.f()` for `import a.b`), including inside nested functions and Python function-local imports. Shadowed or reassigned names, `new f()`, tagged templates, decorators, `u[f]()`, `u.v.f()` in JavaScript/TypeScript, `this.f()`, calls inside `with` or after `eval`, and calls after the 4,000,000-step allowance stay `NULL`.
- Rust storage validation (`crates/store/src/import_names.rs`, `reference_write.rs`) validates every row before insertion, drops invalid or over-cap rows, marks `import_names_complete = 0`, compacts ordinals densely, and clears any `import_ordinal` whose row was dropped or violates the CHECK constraint. `CallSnapshot::import_names(path)` reads one pinned file's rows in ordinal order by primary-key prefix, bounded by 4,096 rows.
- Extractor ids bump to `rhumbly.treesitter.typescript/4`, `rhumbly.treesitter.javascript/4`, and `rhumbly.treesitter.python/4`. No new dev-corpus precision number. The holdout stays untouched.

### Linking calls through imports (stage 2, no migration)

Stage 2 resolves TypeScript, JavaScript and Python calls carrying `reference.import_ordinal` to a single top-level function in the imported file with certainty `inferred`, resolution `imported`, and resolver `rhumbly.import/1`.

- Module and export resolution is shared as one pure function (`rhumbly_store::resolve_import_call` over `ImportLookup`) used by both `crates/search/src/calls/narrowing/imported/` (with a per-query cache charged to `state.charge_lookup`) and `crates/graph/src/project/calls/imported.rs` so search (`callers`, `callees`, `path`, `impact`, `architecture`) and graph projections cannot drift apart.
- TypeScript and JavaScript resolve only relative specifiers (`./`, `../`, `.`, `..`) inside the pinned generation in fixed order: written path (with `.ts`/`.tsx`, `.mts`, `.cts` counterparts checked first for written `.js`/`.jsx`/`.mjs`/`.cjs`), the path with `.ts`, `.tsx`, `.d.ts`, `.js`, `.jsx`, `.mts`, `.cts`, `.mjs`, `.cjs`, then `/index` with the same extensions. A first match ending in `.d.ts` (declaration without a body) does not link.
- Python resolves leading-dot relative imports up from the file's package directory, and absolute `a.b` imports against the repository root, `src/`, and the topmost folder without `__init__.py` above the calling file (`a/b.py` or `a/b/__init__.py`). Conflicting matches across roots do not link. Submodules imported via `from . import sub` or `from pkg import sub` act as namespaces for `sub.f()` and never link as functions for `sub()`.
- Export traversal follows named, default (only when `export default` names the function), namespace (`*`), re-export, and `export * from` rows (never forwarding `default` through `export *`). Traversal aborts and falls back to `candidate` / `name_match` when any visited file has `import_names_complete = 0`, lacks current-extractor rows, exports the same name twice, has conflicting `export *` targets, contains a cycle, exceeds 8 hops or 64 files, hits a cap, deadline, or invalid row, or yields a final definition whose name differs from the called name.
- The target is the function whose name stands exactly at the range of the export row. A row for a name of its own file gets the range of that name in its one module-level function declaration, also for `export { f }`, `export default f` and CommonJS. A function that only shares the name, for example inside a callback, is never a target. A class, a variable, a capped or incomplete definition scan, and historical or unpublished rows fall back to `candidate` / `name_match`.
- A name that its module binds again does not link: an assignment anywhere in the file, a second declaration, and in Python also `del`, a loop, `with`, `except` or `case` target, an import, and `global` in a function. Extraction writes a second export row for it, which makes the name ambiguous. A file that changes its exports in a way that names nothing (`eval`, `Object.assign(exports, ...)`, `delete exports.f`, a write through `globals()`) has an incomplete list. A decorated Python function links to its definition, although a decorator can return another function. Every other name of a Python module gets one row that covers the whole file and matches no definition, so an attribute of a package never resolves to a submodule of that name.
- One query resolves each import row, receiver kind and called name once. A resolution reads at most 65,536 export rows, and both search and graph stop at the deadline of the query.
- No schema migration and no extractor id bump (uses schema 14 and `typescript/4`, `javascript/4`, `python/4`). No new dev-corpus precision number. The holdout stays untouched.

### Linking calls through imports (stage 3, no migration)

Stage 3 extends stage 2 without a schema migration (reusing schema 14 tables) across Python `@overload`, named TypeScript/JavaScript modules, and same-repository Go packages.

- **Python `@overload`:** a module-level `def` decorated with a decorator whose last segment is `overload` (`@overload`, `@typing.overload`, `@t.overload`, `@typing_extensions.overload`) emits no `import_name` export row. When the exporting file has exactly one local export row for the called name, linking selects the unique containerless `SymbolKind::Function` definition whose `name_range` equals that row's range, even when overload stubs stand in the same file (TypeScript overload `function_signature` nodes emit neither symbols nor export rows and behave the same). Two local export rows (such as `if`/`else` definitions) stay ambiguous, and same-file plain calls (`plain_scope = 'file'`) are unchanged.
- **TypeScript and JavaScript named modules:** non-relative specifiers try the nearest `tsconfig.json` or `jsconfig.json` in or above the importing file first (`compilerOptions.baseUrl` and `paths`, with relative `extends` up to 8 levels where child `paths` replaces parent `paths` and relative paths resolve against the file that contains them; JSONC comments and trailing commas; exact pattern beats longest-prefix single-`*` pattern; first existing candidate wins), then repository `package.json` manifests (unique `name` matching the specifier or package prefix; bare entry tries `source`, then `types`/`module`/`main` when in the generation and not `.d.ts`, else `src/index`, else `index`; subpath tries below package then below `src/`; `exports` maps are not read; duplicate package names do not link). Configuration files are read only when hash-verified against the pinned generation (`open_regular_file`, no symlinks, never outside the repository), bounded at 1 MiB each and 64 files per query, cached per query and charged to lookup memory. Graph projections resolve these links when given a workspace root (`from_store`, `from_workspace_store`, `from_snapshot_in_workspace`); `from_snapshot` without a workspace root leaves config-backed links out. A configuration that is invalid, changed since the index, or larger than 1,000 patterns or 16 targets per pattern resolves nothing, also not through packages. A pattern that matches without a file does not continue with `baseUrl`. A package in a test, fixture, mock or `node_modules` folder counts only for files of the same folder.
- **Go repository packages:** extraction emits `import_name` rows for Go imports (`local` = alias or last path segment without `/vN`/`.vN` version suffix, `imported = '*'`, `module` = import path; `_` and `.` emit no row; a `.` import leaves every `import_ordinal` in the file `NULL`; duplicate local names leave `import_ordinal` `NULL`; `import_names_complete` is unused for Go). Unbound `pkg.F()` records `import_ordinal`; receivers typed as `pkg.T` or `*pkg.T` (parameters, receivers, `var`, struct fields, composite literals) record both `receiver_type = 'T'` and `import_ordinal`, never bare `T` without its package. Linking parses hash-verified `go.mod` `module` lines (ignoring `replace` and `go.work`; longest module path wins; a folder below a nested `go.mod` belongs to that module), refuses calls when another file of the calling package declares `local` at package level, links `pkg.F()` to the single non-`_test.go` containerless function in the target folder (`inferred`, `imported`, `rhumbly.import/1`) by the `PlainScope::Package` uniqueness rule, and links `x.M()` on `pkg.T` to methods of container `T` in non-`_test.go` files of the target folder (`inferred`, `receiver_type`, `rhumbly.receivertype/2`). Standard-library and external-dependency imports stay `candidate` / `name_match` and never link to repository types of the same short name.
- Extractor ids bump to `rhumbly.treesitter.python/5` and `rhumbly.treesitter.go/4` (`typescript/4` and `javascript/4` are unchanged). No new dev-corpus precision number. The holdout stays untouched.

## Tests

Truth derivation (reference roles, import exclusion, domain-separated sampling), metric table tests, Rhumbly runner on a fixture, end-to-end CLI truth build with the fake indexer producing one call-site query.
