# Independent truth

Read the fixture source and task intent to annotate relevant paths and half-open UTF-8 byte ranges. A missing start or end uses the corresponding file boundary. Relevance grade distinguishes supporting from essential evidence. Both grades count toward unweighted recall. Definition labels identify acceptable source ranges for the target. `callers.toml` records manually labeled path and dot-qualified enclosing symbol pairs keyed by query ID. Each entry references a relevance annotation by its path and starting byte offset.

Record the source, author, and adjudication status for each query. Accept manual annotations and independent compiler or static-analyzer evidence. For the heldout protocol, review disagreements separately and record direct targets, possible dispatch targets, and observed runtime evidence as distinct classes. Agreement statistics are pending independent adjudication.


## Generated SCIP truth

`rhumbly eval truth build` derives definition labels from SCIP indexes: `rust-analyzer`, `scip-dotnet` and `scip-php`. A label is a definition occurrence (role bit `0x1`) of a non-local symbol whose last descriptor is a type, term, method or macro.

- **Target.** The target is `<container>.<name>`, where the container is the nearest enclosing type descriptor; with no enclosing type, the target is the bare name. For rust-analyzer's `impl#[SelfType][Trait]`, the self type is reduced to its name, so `&'a mut ser::Serializer<W, F>` becomes `Serializer`.
- **Span.** The span is the identifier range converted to UTF-8 bytes at this boundary.
- **Encodings.** When a document's position encoding is unspecified, the UTF-8 and UTF-16 readings must agree; if they don't, the label is dropped as `ambiguous_encoding`. Document language fields are ignored.
- **Exclusions.** Non-identifier names (constructors, operators, generic impl types that cannot be reduced), missing or unreadable files, invalid ranges, and targets with more than 50 definitions are excluded. Each exclusion is counted by reason in the `.meta.json`.

Independence: this truth is independent only while Rhumbly does not ingest SCIP output from the same tool. Once a semantic adapter consumes `scip-dotnet` or `scip-php`, those indexers can no longer score Rhumbly for that language.

The development labels, including the caller supplements, are unadjudicated and ineligible for published results. For compiler and static truth, the allowed tool names are `rustc`, `rust-analyzer`, `roslyn`, `scip-dotnet`, `scip-php`, `phpstan`, `psalm`, and `scip-rust`. Sources and authors containing `rhumbly` or `tree-sitter` are rejected regardless of case.
