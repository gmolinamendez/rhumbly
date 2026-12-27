#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use proptest::prelude::*;
use rhumbly_adapters::cross_repo::{CrossRepoLimits, FactKind, extract};

const FORMATS: &[(&str, &str, FactKind, &str)] = &[
    (
        "Cargo.toml",
        "[package]\nname = 'frontend'\nversion = '1.0.0'\n[dependencies]\nshared = '2.0'\n",
        FactKind::Dependency,
        "shared",
    ),
    (
        "Cargo.lock",
        "version = 4\n[[package]]\nname = 'shared'\nversion = '2.0.0'\n",
        FactKind::Locked,
        "shared",
    ),
    (
        "composer.json",
        r#"{"name":"app/frontend","require":{"vendor/shared":"^2.0"}}"#,
        FactKind::Dependency,
        "vendor/shared",
    ),
    (
        "composer.lock",
        r#"{"packages":[{"name":"vendor/shared","version":"2.0.0"}]}"#,
        FactKind::Locked,
        "vendor/shared",
    ),
    (
        "frontend.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="Shared" Version="2.0.0" /></ItemGroup></Project>"#,
        FactKind::Dependency,
        "Shared",
    ),
    (
        "packages.lock.json",
        r#"{"version":1,"dependencies":{"net8.0":{"Shared":{"type":"Direct","requested":"[2.0.0, )","resolved":"2.0.0"}}}}"#,
        FactKind::Locked,
        "Shared",
    ),
    (
        "package.json",
        r#"{"description":"é","name":"frontend","dependencies":{"shared":"^2.0.0"}}"#,
        FactKind::Dependency,
        "shared",
    ),
    (
        "package-lock.json",
        r#"{"name":"frontend","lockfileVersion":3,"packages":{"":{"name":"frontend","version":"1.0.0"},"node_modules/shared":{"version":"2.0.0"}}}"#,
        FactKind::Locked,
        "shared",
    ),
    (
        "pyproject.toml",
        "[project]\nname = \"frontend\"\nversion = \"1.0.0\"\ndependencies = [\"shared>=2.0\"]\n",
        FactKind::Dependency,
        "shared",
    ),
    (
        "requirements.txt",
        "# deps\nshared>=2.0\n",
        FactKind::Dependency,
        "shared",
    ),
    (
        "rhumbly-services.json",
        r#"{"services":[{"name":"frontend","repo":"https://example.test/frontend","package":"app/frontend","ecosystem":"composer","contracts":[{"kind":"openapi","path":"api.yaml"}]}]}"#,
        FactKind::Service,
        "frontend",
    ),
];

#[test]
fn supported_formats_extract_source_grounded_facts() {
    for (path, source, kind, name) in FORMATS {
        let extracted =
            extract(path, source.as_bytes(), &CrossRepoLimits::default()).expect("extract facts");
        let fact = extracted
            .facts
            .iter()
            .find(|fact| fact.kind == *kind && fact.name == *name);
        assert!(fact.is_some(), "{path} did not produce {name} ({kind:?})");
        let fact = fact.expect("matching fact");
        let start = usize::try_from(fact.byte_range.start()).expect("start offset");
        let end = usize::try_from(fact.byte_range.end()).expect("end offset");

        assert!(!extracted.truncated, "{path}");
        assert!(
            source
                .get(start..end)
                .is_some_and(|text| text.contains(name)),
            "{path} did not ground {name} at {start}..{end}",
        );
    }
}

#[test]
fn repository_url_userinfo_is_removed_from_extracted_facts() {
    let source = br#"{"services":[{"name":"frontend","repo":"https://rhumbly-user:rhumbly-password@example.test/frontend","package":"frontend","ecosystem":"npm","contracts":[{"kind":"openapi","path":"api.yaml"}]}]}"#;

    let result = extract("rhumbly-services.json", source, &CrossRepoLimits::default())
        .expect("extract service mapping");

    let binding = result
        .facts
        .iter()
        .find(|fact| fact.kind == FactKind::Binding)
        .expect("explicit service binding");
    assert_eq!(
        binding.source.as_deref(),
        Some("https://example.test/frontend")
    );
    let facts = format!("{:?}", result.facts);
    assert!(!facts.contains("rhumbly-user"));
    assert!(!facts.contains("rhumbly-password"));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, rng_seed: proptest::test_runner::RngSeed::Fixed(2316), ..ProptestConfig::default() })]

    #[test]
    fn dependency_range_accounts_for_utf8_bytes_before_its_key(
        prefix_length in 0..64usize,
        dependency in "[a-z]{1,20}",
    ) {
        let prefix = "é".repeat(prefix_length);
        let source = format!(
            r#"{{"name":"frontend","description":"{prefix}","dependencies":{{"{dependency}":"^2"}}}}"#
        );
        let extracted = extract("package.json", source.as_bytes(), &CrossRepoLimits::default())
            .expect("extract dependencies");
        let fact = extracted.facts.iter().find(|fact| fact.kind == FactKind::Dependency)
            .expect("dependency");
        let start = usize::try_from(fact.byte_range.start()).expect("start");
        let end = usize::try_from(fact.byte_range.end()).expect("end");
        let expected_token = format!(r#""{dependency}":""#);
        let expected_start = source.rfind(&expected_token).expect("dependency key");
        prop_assert_eq!(start, expected_start);
        prop_assert!(source.get(start..end).is_some_and(|text| text.contains(&dependency)));
    }

    #[test]
    fn arbitrary_manifest_bytes_only_produce_nonempty_in_bounds_ranges(
        bytes in proptest::collection::vec(any::<u8>(), 0..1024),
        max_input_bytes in 0..1024usize,
        max_packages in 0..8usize,
        max_dependencies in 0..8usize,
    ) {
        let limits = CrossRepoLimits {
            max_input_bytes, max_packages, max_dependencies,
            ..CrossRepoLimits::default()
        };
        for (path, ..) in FORMATS {
            let result = extract(path, &bytes, &limits);
            if bytes.len() > max_input_bytes {
                prop_assert!(matches!(result, Err(rhumbly_adapters::cross_repo::ExtractError::TooLarge)));
            }
            if let Ok(extracted) = result {
                prop_assert!(extracted.facts.len() <= max_packages + max_dependencies);
                for fact in extracted.facts {
                    let range = fact.byte_range;
                    prop_assert!(range.start() < range.end());
                    prop_assert!(range.end() <= bytes.len() as u64);
                }
            }
        }
    }
}

#[test]
fn dependency_limit_reports_truncation_and_preserves_identity() {
    let source = br#"{"name":"frontend","dependencies":{"first":"^1","second":"^2"}}"#;
    let limits = CrossRepoLimits {
        max_dependencies: 1,
        ..CrossRepoLimits::default()
    };

    let extracted = extract("package.json", source, &limits).expect("extract bounded facts");

    assert!(extracted.truncated);
    assert_eq!(extracted.facts.len(), 2);
    assert!(
        extracted
            .facts
            .iter()
            .any(|fact| fact.kind == FactKind::Identity)
    );
    assert!(
        extracted
            .facts
            .iter()
            .any(|fact| fact.kind == FactKind::Dependency)
    );
}

#[test]
fn service_contract_carries_the_explicit_kind_and_path() {
    let source =
        br#"{"services":[{"name":"frontend","contracts":[{"kind":"openapi","path":"api.yaml"}]}]}"#;

    let extracted = extract("rhumbly-services.json", source, &CrossRepoLimits::default())
        .expect("extract contracts");

    let contract = extracted
        .facts
        .iter()
        .find(|fact| fact.kind == FactKind::Contract)
        .expect("explicit contract");
    assert_eq!(contract.name, "frontend");
    assert_eq!(contract.contract_kind.as_deref(), Some("openapi"));
    assert_eq!(contract.local_path.as_deref(), Some("api.yaml"));
}

#[test]
fn python_pyproject_extracts_pep621_and_poetry_dependencies() {
    let source = "\
[project]\n\
name = \"demo-app\"\n\
version = \"0.2.0\"\n\
dependencies = [\n\
    \"requests[socks]>=2.28,<3\",\n\
    \"uvicorn==0.29.0; python_version >= '3.9'\",\n\
]\n\
\n\
[project.optional-dependencies]\n\
dev = [\"pytest>=8.0\"]\n\
\n\
[tool.poetry.dependencies]\n\
python = \"^3.11\"\n\
httpx = { version = \"^0.27\", optional = true }\n";

    let extracted = extract(
        "pyproject.toml",
        source.as_bytes(),
        &CrossRepoLimits::default(),
    )
    .expect("extract pyproject");

    let id = extracted
        .facts
        .iter()
        .find(|f| f.kind == FactKind::Identity)
        .expect("identity");
    assert_eq!(id.name, "demo-app");
    assert_eq!(id.version.as_deref(), Some("0.2.0"));

    let deps: Vec<_> = extracted
        .facts
        .iter()
        .filter(|f| f.kind == FactKind::Dependency)
        .collect();
    let names: Vec<_> = deps.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, vec!["requests", "uvicorn", "pytest", "httpx"]);
    assert_eq!(deps[0].version.as_deref(), Some(">=2.28,<3"));
    assert_eq!(deps[1].version.as_deref(), Some("==0.29.0"));
    assert_eq!(deps[3].version.as_deref(), Some("^0.27"));
}

#[test]
fn python_requirements_handles_comments_extras_specifiers_and_size_cap() {
    let source = "\
# leading comment\n\
-r base.txt\n\
fastapi[all]>=0.110.0  # inline comment\n\
pydantic==2.6.4 ; python_version >= '3.8'\n\
my-lib @ https://user:secret@example.com/pkg.whl\n\
git+https://example.com/repo.git#egg=ignored\n";

    let extracted = extract(
        "requirements.txt",
        source.as_bytes(),
        &CrossRepoLimits::default(),
    )
    .expect("extract requirements");

    let deps: Vec<_> = extracted
        .facts
        .iter()
        .filter(|f| f.kind == FactKind::Dependency)
        .collect();
    assert_eq!(deps.len(), 3);
    assert_eq!(deps[0].name, "fastapi");
    assert_eq!(deps[0].version.as_deref(), Some(">=0.110.0"));
    assert_eq!(deps[1].name, "pydantic");
    assert_eq!(deps[1].version.as_deref(), Some("==2.6.4"));
    assert_eq!(deps[2].name, "my-lib");
    assert_eq!(
        deps[2].source.as_deref(),
        Some("https://example.com/pkg.whl")
    );

    let capped = extract(
        "requirements.txt",
        source.as_bytes(),
        &CrossRepoLimits {
            max_input_bytes: 16,
            ..CrossRepoLimits::default()
        },
    );
    assert!(matches!(
        capped,
        Err(rhumbly_adapters::cross_repo::ExtractError::TooLarge)
    ));
}

#[test]
fn milestone_five_lockfiles_expose_resolved_package_versions() {
    let fixtures = [
        (
            "go.sum",
            "example.org/shared v2.0.0+incompatible h1:hash\nexample.org/shared v2.0.0+incompatible/go.mod h1:hash\n",
            "example.org/shared",
            "v2.0.0+incompatible",
        ),
        (
            "poetry.lock",
            "[[package]]\nname = 'shared'\nversion = '2.0.0'\n",
            "shared",
            "2.0.0",
        ),
        (
            "uv.lock",
            "[[package]]\nname = 'shared'\nversion = '2.0.0'\n",
            "shared",
            "2.0.0",
        ),
        (
            "requirements.txt",
            "shared==2.0.0\nunpinned==2.*\n",
            "shared",
            "2.0.0",
        ),
        (
            "obj/project.assets.json",
            r#"{"libraries":{"Shared/2.0.0":{"type":"package"},"Local/1.0.0":{"type":"project"}}}"#,
            "Shared",
            "2.0.0",
        ),
        (
            "pnpm-lock.yaml",
            "lockfileVersion: '9.0'\npackages:\n  '@vendor/shared@2.0.0':\n    resolution: {integrity: sha512-hash}\n",
            "@vendor/shared",
            "2.0.0",
        ),
        (
            "pnpm-lock.yaml",
            "lockfileVersion: '6.0'\npackages:\n  /@vendor/shared@2.0.0(peer@3.0.0):\n    resolution: {integrity: sha512-hash}\n",
            "@vendor/shared",
            "2.0.0",
        ),
        (
            "yarn.lock",
            "# yarn lockfile v1\n\n\"@vendor/shared@^2.0\":\n  version \"2.0.0\"\n",
            "@vendor/shared",
            "2.0.0",
        ),
        (
            "yarn.lock",
            "__metadata:\n  version: 8\n\n\"@vendor/shared@npm:^2.0\":\n  version: 2.0.0\n  resolution: \"@vendor/shared@npm:2.0.0\"\n",
            "@vendor/shared",
            "2.0.0",
        ),
    ];
    for (path, source, name, version) in fixtures {
        let result = extract(path, source.as_bytes(), &CrossRepoLimits::default());
        let locked: Vec<_> = result
            .expect(path)
            .facts
            .into_iter()
            .filter(|fact| fact.kind == FactKind::Locked)
            .collect();
        assert_eq!(locked.len(), 1, "{path}");
        assert_eq!(locked[0].name, name, "{path}");
        assert_eq!(locked[0].version.as_deref(), Some(version), "{path}");
    }
}

proptest! {
    #[test]
    fn milestone_five_lockfile_offsets_are_bounded(input in ".{0,2048}") {
        for path in ["go.sum", "poetry.lock", "uv.lock", "requirements.txt", "obj/project.assets.json", "pnpm-lock.yaml", "yarn.lock"] {
            let limits = CrossRepoLimits { max_packages: 8, max_dependencies: 8, ..Default::default() };
            if let Ok(result) = extract(path, input.as_bytes(), &limits) {
                prop_assert!(result.facts.len() <= 16);
                for fact in result.facts {
                    let start = fact.byte_range.start() as usize;
                    let end = fact.byte_range.end() as usize;
                    prop_assert!(start < end && input.get(start..end).is_some());
                }
            }
        }
    }
}
