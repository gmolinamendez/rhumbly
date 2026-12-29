use super::*;
#[path = "tests/environment.rs"]
mod environment_settings;
mod reliability;
#[cfg(unix)]
mod security;
#[cfg(unix)]
use std::time::Instant;
use std::{ffi::OsStr, path::Path};

fn options() -> Options {
    Options {
        languages: Vec::new(),
        trust_tool: true,
        allow_network: false,
        setup: false,
        timeout: Duration::from_secs(1),
        tool_overrides: Vec::new(),
        cancel: None,
    }
}

#[test]
fn detects_manifests_and_filters_languages() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    fs::create_dir(root.path().join("nested"))?;
    for manifest in [
        "Cargo.toml",
        "nested/App.csproj",
        "composer.json",
        "package.json",
        "requirements.txt",
        "go.mod",
    ] {
        fs::write(root.path().join(manifest), "")?;
    }
    let workspace = discover(root.path())?;
    let limits = WalkLimits::default();
    let files = walk(&workspace, &limits)?.files;
    let plans = plan::detect(&files, &[]);
    let mut command = std::process::Command::new("scip-dotnet");
    plan::add_dotnet_projects(&mut command, &workspace.root, &files)?;
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        [rhumbly_core::simplified(&workspace.root.join("nested/App.csproj")).as_os_str()]
    );
    assert_eq!(
        plans
            .iter()
            .filter(|plan| !plan.detected)
            .map(|plan| plan.language)
            .collect::<Vec<_>>(),
        [Language::TypeScript, Language::JavaScript]
    );
    assert!(
        plans
            .iter()
            .any(|plan| plan.language == Language::JavaScript && plan.no_config)
    );
    let report = Report::from_plans(plans);
    let javascript = report
        .languages
        .iter()
        .find(|report| report.language == "javascript");
    assert!(javascript.is_some_and(|report| {
        report.status == Status::Skipped && report.detail.as_deref() == Some("no tsconfig")
    }));
    fs::write(root.path().join("jsconfig.json"), "{}")?;
    let files = walk(&workspace, &limits)?.files;
    let plans = plan::detect(&files, &[Language::JavaScript]);
    assert!(plans[0].detected);
    assert!(!plans[0].no_config);
    fs::write(root.path().join("tsconfig.json"), "{}")?;
    let files = walk(&workspace, &limits)?.files;
    let plans = plan::detect(&files, &[Language::TypeScript, Language::JavaScript]);
    assert_eq!(plans.len(), 2);
    assert!(plans[0].detected);
    assert!(!plans[1].detected);
    assert!(plan::detect(&files, &[Language::JavaScript])[0].detected);
    Ok(())
}

#[test]
fn argv_and_environment_follow_language_and_network_policy() {
    let root = Path::new("/repo");
    let cache = Path::new("/cache");
    let output = Path::new("/artifact/index.scip");
    let workspace = Workspace {
        root: root.to_owned(),
        git_dir: None,
        revision: None,
        kind: rhumbly_workspace::WorkspaceKind::Plain,
    };
    let paths = ToolPaths::new(&workspace, None);
    let cases: [(Language, &[&str], &str, &str); 7] = [
        (
            Language::Rust,
            &["scip", "."],
            "CARGO_TARGET_DIR",
            "/cache/target",
        ),
        (
            Language::CSharp,
            &["index", "--skip-dotnet-restore"],
            "NUGET_PACKAGES",
            "/cache/nuget",
        ),
        (Language::Php, &[], "COMPOSER_DISABLE_NETWORK", "1"),
        (
            Language::TypeScript,
            &["index"],
            "npm_config_offline",
            "true",
        ),
        (
            Language::JavaScript,
            &["index", "jsconfig.json"],
            "npm_config_cache",
            "/cache/npm",
        ),
        (
            Language::Python,
            &["index", ".", "--project-name", "repo"],
            "PIP_NO_INDEX",
            "1",
        ),
        (Language::Go, &[], "GOFLAGS", "-mod=readonly"),
    ];
    for (language, args, key, value) in cases {
        let plan = Plan {
            language,
            detected: true,
            no_config: false,
        };
        let mut command =
            environment::command(Path::new("/tool"), root, cache, false, language, &paths);
        plan.add_arguments(&mut command, root, output, false);
        let mut expected = args.to_vec();
        if language != Language::Php {
            expected.extend(["--output", "/artifact/index.scip"]);
        }
        assert_eq!(command.get_args().collect::<Vec<_>>(), expected);
        let environment: BTreeMap<_, _> = command.get_envs().collect();
        // Compared as paths: cache directories are joined with the platform separator.
        let actual = environment.get(OsStr::new(key)).copied().flatten();
        assert_eq!(actual.map(Path::new), Some(Path::new(value)));
        assert!(!environment.contains_key(OsStr::new("GITHUB_TOKEN")));
        assert!(!environment.contains_key(OsStr::new("COMPOSER_AUTH")));
    }
    for network in [false, true] {
        let command = environment::command(
            Path::new("/tool"),
            root,
            cache,
            network,
            Language::Go,
            &paths,
        );
        let environment: BTreeMap<_, _> = command.get_envs().collect();
        let get = |key: &str| environment.get(OsStr::new(key)).copied().flatten();
        assert_eq!(get("GOTOOLCHAIN"), Some(OsStr::new("local")));
        assert_eq!(get("GOFLAGS"), Some(OsStr::new("-mod=readonly")));
        assert_eq!(get("CGO_ENABLED"), Some(OsStr::new("0")));
        assert_eq!(get("GOENV"), Some(OsStr::new("off")));
        assert_eq!(get("GOVCS"), Some(OsStr::new("*:off")));
        assert_eq!(get("GOWORK"), Some(OsStr::new("off")));
        assert_eq!(
            get("GOPROXY"),
            Some(OsStr::new(if network {
                "https://proxy.golang.org"
            } else {
                "off"
            }))
        );
    }
}

#[test]
fn trust_and_network_are_checked_before_execution() {
    let plans = [Plan {
        language: Language::Php,
        detected: true,
        no_config: false,
    }];
    let mut options = options();
    options.trust_tool = false;
    options.setup = true;
    assert!(
        matches!(validate(&options, &plans, &BTreeMap::new()), Err(SemanticError::TrustRequired(tools))
        if tools.contains("scip-php") && tools.contains("composer install"))
    );
    options.trust_tool = true;
    assert!(matches!(
        validate(&options, &plans, &BTreeMap::new()),
        Err(SemanticError::SetupNetwork)
    ));
    options.allow_network = true;
    assert!(validate(&options, &plans, &BTreeMap::new()).is_ok());
}

#[test]
fn source_changes_are_detected_by_content() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let file = root.path().join("lib.rs");
    fs::write(&file, "fn old() {}")?;
    let workspace = discover(root.path())?;
    let limits = WalkLimits::default();
    let files = walk(&workspace, &limits)?.files;
    let before = source::snapshot(&workspace, &files, &limits)?;
    assert_eq!(
        source::changed(&before, &source::snapshot(&workspace, &files, &limits)?),
        None
    );
    fs::write(file, "fn new() {}")?;
    let after = source::snapshot(&workspace, &files, &limits)?;
    assert_eq!(
        source::changed(&before, &after),
        Some(RelativePath::new("lib.rs")?)
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn watchdog_times_out_and_keeps_bounded_stderr() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let mut command = std::process::Command::new("/bin/sh");
    command.args(["-c", "while :; do printf 'trace\\n' >&2; done"]);
    let start = Instant::now();
    let result = process::run(
        &mut command,
        start + Duration::from_millis(100),
        &directory.path().join("index.scip"),
        None,
    )?;
    assert!(matches!(result.status, process::Outcome::Timeout));
    assert!(result.stderr.len() <= 4096 && !result.stderr.is_empty());
    Ok(())
}
