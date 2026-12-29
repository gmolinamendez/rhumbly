use super::*;

#[test]
fn command_uses_synthetic_homes_and_language_hardening() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let workspace = discover(root.path())?;
    let paths = ToolPaths::new(&workspace, None);
    let cache = root.path().join("semantic-cache");
    let cases: &[(Language, &[(&str, &str)])] = &[
        (
            Language::Rust,
            &[("RUSTUP_AUTO_INSTALL", "0"), ("CARGO_NET_OFFLINE", "true")],
        ),
        (
            Language::CSharp,
            &[
                ("MSBUILDDISABLENODEREUSE", "1"),
                ("DOTNET_CLI_USE_MSBUILD_SERVER", "0"),
                ("UseSharedCompilation", "false"),
                ("DOTNET_CLI_TELEMETRY_OPTOUT", "1"),
            ],
        ),
        (Language::Php, &[("COMPOSER_NO_INTERACTION", "1")]),
        (
            Language::TypeScript,
            &[
                ("NPM_CONFIG_IGNORE_SCRIPTS", "true"),
                ("YARN_ENABLE_SCRIPTS", "0"),
                ("YARN_IGNORE_PATH", "1"),
                ("COREPACK_ENABLE_NETWORK", "0"),
            ],
        ),
        (
            Language::JavaScript,
            &[
                ("NPM_CONFIG_IGNORE_SCRIPTS", "true"),
                ("YARN_ENABLE_SCRIPTS", "0"),
                ("YARN_IGNORE_PATH", "1"),
                ("COREPACK_ENABLE_NETWORK", "0"),
            ],
        ),
        (
            Language::Python,
            &[
                ("PYTHONSAFEPATH", "1"),
                ("PYTHONNOUSERSITE", "1"),
                ("PYTHONDONTWRITEBYTECODE", "1"),
            ],
        ),
    ];
    for &(language, settings) in cases {
        let command = environment::command(
            Path::new("/tool"),
            root.path(),
            &cache,
            false,
            language,
            &paths,
        );
        let environment: BTreeMap<_, _> = command.get_envs().collect();
        let get = |key: &str| environment.get(OsStr::new(key)).copied().flatten();
        for (key, dir) in [
            ("HOME", "home"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_CACHE_HOME", "xdg-cache"),
            ("XDG_DATA_HOME", "data"),
        ] {
            assert_eq!(get(key), Some(cache.join(dir).as_os_str()));
        }
        assert_eq!(get("GIT_CONFIG_GLOBAL"), Some(OsStr::new("/dev/null")));
        assert_eq!(get("GIT_CONFIG_NOSYSTEM"), Some(OsStr::new("1")));
        for &(key, value) in settings {
            assert_eq!(get(key), Some(OsStr::new(value)), "{language:?} {key}");
        }
    }
    Ok(())
}

// Ownership and ACL checks need `unsafe` code on Windows, so no directory is trusted there.
#[cfg(windows)]
#[test]
fn dotnet_root_is_never_trusted() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    let workspace = discover(root.path())?;
    let paths = ToolPaths::new(&workspace, None);
    let inside = root.path().join("dotnet");
    std::fs::create_dir(&inside)?;

    for candidate in [outside.path(), inside.as_path()] {
        let (dotnet_root, path) = paths.dotnet_path(Some(candidate));
        assert_eq!(dotnet_root, None);
        assert_eq!(path, paths.joined_path());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn dotnet_root_leads_path_only_when_trusted_and_outside_the_workspace()
-> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let workspace = discover(root.path())?;
    let search = env::join_paths([Path::new("/bin")])?;
    let paths = ToolPaths::new(&workspace, Some(&search));

    let trusted = Path::new("/usr/bin").canonicalize()?;
    let (dotnet_root, path) = paths.dotnet_path(Some(&trusted));
    assert_eq!(dotnet_root.as_deref(), Some(trusted.as_path()));
    let entries: Vec<PathBuf> = env::split_paths(&path).collect();
    assert_eq!(
        entries.first(),
        Some(&trusted),
        "dotnet root must resolve first"
    );

    let inside = root.path().join("dotnet");
    std::fs::create_dir(&inside)?;
    let (dotnet_root, path) = paths.dotnet_path(Some(&inside));
    assert_eq!(
        dotnet_root, None,
        "a workspace-controlled .NET root is never trusted"
    );
    assert_eq!(path, paths.joined_path());
    Ok(())
}
