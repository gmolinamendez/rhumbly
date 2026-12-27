# Source of a definition

`rhumbly symbol QUERY --source` prints each matching definition with its source, first to last line (FR-03, FR-11):

```text
src/lib.rs:2:4: function refresh  fn refresh() {
2	fn refresh() {
3	    reload();
4	}
-- 1 results generation 1
```

- The text comes from the file after its bytes were checked against the index. A file that changed since indexing is left out and counted, as in every lookup.
- Every line has its line number and a tab before it. Tabs in the source stay tabs. Line endings are not shown, and other control characters are escaped as `\u{..}`, which looks the same as that text written in the source. Use `--format json` when exact bytes matter.
- The first line includes its indentation. If other code precedes the definition on that line, the source starts at the definition.
- What belongs to a definition is what the parser puts in it. Comments above it are never included. Python decorators, PHP attributes and C# attributes are; Rust attributes such as `#[cfg(unix)]` are not, and neither are TypeScript decorators on methods and exported classes, `export`, the `const` of `const x = …`, or Go's `const` and `type`. Read the lines above the first one before relying on them.
- `--budget` is a hard limit. A definition that does not fit is cut between lines, never inside one, and the first lines of the answer say so: `the source of … is cut: lines 13-80 of 13-222`, with the budget to use where one within the 1 MiB maximum is enough. Later definitions with the same name are counted but not shown.
- In a file that is not UTF-8, U+FFFD stands for each invalid byte sequence in every format, and the answer says so.

`--snippet` returns at most the first 400 bytes of each definition. It cannot be combined with `--source`.

In JSON, `--source` adds `source` to each result, with `text`, `first_line`, `last_line`, `total_lines` and `truncated`. `text` keeps tabs, line endings and control characters as they are in the file, except in a file that is not UTF-8.
