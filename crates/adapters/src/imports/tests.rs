use crate::{ExtractLimits, extractor_for};
use rhumbly_core::{ExtractionStatus, Language};

#[test]
fn import_specifiers_and_aliases_are_source_grounded() -> Result<(), crate::AdapterError> {
    type ImportCase<'a> = (Language, &'a str, &'a [(&'a str, Option<&'a str>)]);
    let cases: &[ImportCase<'_>] = &[
        (
            Language::Rust,
            "mod helpers; use crate::tools::{self, Read as R, Write};",
            &[
                ("self::helpers", None),
                ("crate::tools", None),
                ("crate::tools::Read", Some("R")),
                ("crate::tools::Write", None),
            ],
        ),
        (
            Language::CSharp,
            "global using Alias = System.IO; using static System.Math;",
            &[("System.IO", Some("Alias")), ("System.Math", None)],
        ),
        (
            Language::Php,
            "<?php use Acme\\{Service as S, Helper}; require './boot.php'; include_once 'conf.php';",
            &[
                ("Acme\\Service", Some("S")),
                ("Acme\\Helper", None),
                ("./boot.php", None),
                ("conf.php", None),
            ],
        ),
        (
            Language::TypeScript,
            "import d from './a'; export { f } from './b';",
            &[("./a", Some("d")), ("./b", None)],
        ),
        (
            Language::JavaScript,
            "import * as fs from 'node:fs'; const dep = require('./dep'); require(dynamic);",
            &[("node:fs", Some("fs")), ("./dep", Some("dep"))],
        ),
        (
            Language::Python,
            "import a.b as c, d\nfrom .tools import fetch as get\n",
            &[("a.b", Some("c")), ("d", None), (".tools", Some("get"))],
        ),
        (
            Language::Go,
            "package main\nimport (\n alias \"example/pkg\"\n _ `example/init`\n)\n",
            &[("example/pkg", Some("alias")), ("example/init", Some("_"))],
        ),
    ];
    for &(language, source, expected) in cases {
        let result =
            extractor_for(language).extract(source.as_bytes(), &ExtractLimits::default())?;
        let actual = result
            .imports
            .iter()
            .map(|fact| (fact.target.as_str(), fact.alias.as_deref()))
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "{}", language.as_str());
        for fact in result.imports {
            assert!(!fact.range.is_empty());
            assert!(fact.range.end() <= source.len() as u64);
        }
    }
    Ok(())
}

#[test]
fn import_cap_reports_partial_extraction() -> Result<(), crate::AdapterError> {
    let source = "import pkg\n".repeat(super::MAX_IMPORTS + 1);
    let result =
        extractor_for(Language::Python).extract(source.as_bytes(), &ExtractLimits::default())?;
    assert_eq!(result.imports.len(), super::MAX_IMPORTS);
    assert_eq!(result.status, ExtractionStatus::Partial);
    Ok(())
}
