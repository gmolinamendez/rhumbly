use rhumbly_core::{Language, simplified};
use std::{
    env,
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Command,
};

use super::{rustup, tools::ToolPaths};

pub(super) fn create_home(cache: &Path) -> std::io::Result<()> {
    for directory in ["home", "config", "xdg-cache", "data", "tmp"] {
        std::fs::create_dir(cache.join(directory))?;
    }
    Ok(())
}

pub(super) fn command(
    executable: &Path,
    root: &Path,
    cache: &Path,
    network: bool,
    language: Language,
    paths: &ToolPaths<'_>,
) -> Command {
    // Indexers and their runtimes do not accept verbatim Windows paths.
    let (executable, root, cache) = (simplified(executable), simplified(root), simplified(cache));
    let mut command = Command::new(executable);
    command.env_clear().current_dir(root);
    command
        .env("PATH", paths.joined_path())
        .env("HOME", cache.join("home"))
        .env("XDG_CONFIG_HOME", cache.join("config"))
        .env("XDG_CACHE_HOME", cache.join("xdg-cache"))
        .env("XDG_DATA_HOME", cache.join("data"))
        .env("TMPDIR", cache.join("tmp"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    if let Some(lang) = env::var_os("LANG") {
        command.env("LANG", lang);
    }
    match language {
        Language::Rust => rust(&mut command, executable, paths),
        Language::CSharp => dotnet(&mut command, paths),
        _ => {}
    }
    language_environment(&mut command, cache, network, language);
    command
}

/// A user-local .NET install (`DOTNET_ROOT`) must also supply the `dotnet` that the
/// indexer runs for restore; an older system SDK earlier on PATH cannot load the project.
fn dotnet(command: &mut Command, paths: &ToolPaths<'_>) {
    let requested = env::var_os("DOTNET_ROOT").map(PathBuf::from);
    let (root, path) = paths.dotnet_path(requested.as_deref());
    if let Some(root) = root {
        command
            .env("DOTNET_ROOT", simplified(&root))
            .env("PATH", path);
    }
}

fn rust(command: &mut Command, executable: &Path, paths: &ToolPaths<'_>) {
    command.env("RUSTUP_AUTO_INSTALL", "0");
    let home = env::var_os("HOME").map(PathBuf::from);
    let rustup_home = user_dir("RUSTUP_HOME", home.as_deref(), ".rustup")
        .and_then(|path| path.canonicalize().ok())
        .filter(|path| paths.outside(path));
    if let Some(rustup) = &rustup_home {
        command.env("RUSTUP_HOME", simplified(rustup));
    }
    if let Some(toolchain) = pinned_toolchain(paths.workspace_root(), rustup_home.as_deref()) {
        command.env("RUSTUP_TOOLCHAIN", toolchain);
    }
    let cargo_bin = user_dir("CARGO_HOME", home.as_deref(), ".cargo").map(|path| path.join("bin"));
    let toolchain = (executable.file_name() == Some(OsStr::new("rust-analyzer")))
        .then(|| executable.parent())
        .flatten();
    command.env("PATH", paths.rust_path(cargo_bin.as_deref(), toolchain));
}

/// rustup re-reads toolchain files (cwd and ancestors) on every proxy call,
/// including the `cargo`/`rustc` calls rust-analyzer makes. Pinning the channel
/// validated now stops a file written later from choosing the binary. A file that
/// selects a path at spawn time pins a name that cannot exist, so rustup refuses.
fn pinned_toolchain(root: &Path, rustup_home: Option<&Path>) -> Option<String> {
    match rustup::repository_toolchain(root) {
        Ok(Some(channel)) => Some(channel),
        Ok(None) => rustup_home.and_then(rustup::default_toolchain),
        Err(_) => Some(REFUSED_TOOLCHAIN.to_owned()),
    }
}

/// Not an installed toolchain; with auto-install off rustup fails closed.
const REFUSED_TOOLCHAIN: &str = "rhumbly-refused-path-toolchain";

fn user_dir(key: &str, home: Option<&Path>, default: &str) -> Option<PathBuf> {
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            home.filter(|path| path.is_absolute())
                .map(|path| path.join(default))
        })
}

fn language_environment(command: &mut Command, cache: &Path, network: bool, language: Language) {
    match language {
        Language::Rust => {
            command
                .env("CARGO_HOME", cache.join("cargo"))
                .env("CARGO_TARGET_DIR", cache.join("target"));
            if !network {
                command.env("CARGO_NET_OFFLINE", "true");
            }
        }
        Language::CSharp => {
            command
                .env("NUGET_PACKAGES", cache.join("nuget"))
                .env("DOTNET_CLI_HOME", cache)
                .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
                .env("DOTNET_NOLOGO", "1")
                .env("MSBUILDDISABLENODEREUSE", "1")
                .env("DOTNET_CLI_USE_MSBUILD_SERVER", "0")
                .env("UseSharedCompilation", "false")
                .env("DOTNET_CLI_WORKLOAD_UPDATE_NOTIFY_DISABLE", "true")
                .env("NuGetAudit", if network { "true" } else { "false" });
        }
        Language::Php => {
            command
                .env("COMPOSER_NO_INTERACTION", "1")
                .env("COMPOSER_HOME", cache.join("composer"))
                .env("COMPOSER_CACHE_DIR", cache.join("composer-cache"));
            if !network {
                command.env("COMPOSER_DISABLE_NETWORK", "1");
            }
        }
        Language::TypeScript | Language::JavaScript => {
            command
                .env("npm_config_cache", cache.join("npm"))
                .env("NPM_CONFIG_IGNORE_SCRIPTS", "true")
                .env("YARN_ENABLE_SCRIPTS", "0")
                .env("YARN_IGNORE_PATH", "1")
                .env("COREPACK_ENABLE_NETWORK", "0");
            if !network {
                command.env("npm_config_offline", "true");
            }
        }
        Language::Python => {
            command
                .env("PIP_CACHE_DIR", cache.join("pip"))
                .env("PIP_DISABLE_PIP_VERSION_CHECK", "1")
                .env("PYTHONSAFEPATH", "1")
                .env("PYTHONNOUSERSITE", "1")
                .env("PYTHONDONTWRITEBYTECODE", "1");
            if !network {
                command.env("PIP_NO_INDEX", "1");
            }
        }
        Language::Go => {
            command
                .env("GOENV", "off")
                .env("GOTOOLCHAIN", "local")
                .env("GOCACHE", cache.join("go-build"))
                .env("GOMODCACHE", cache.join("go-mod"))
                .env("GOFLAGS", "-mod=readonly")
                .env("CGO_ENABLED", "0")
                .env("GOVCS", "*:off")
                .env("GOWORK", "off");
            if network {
                command.env("GOPROXY", "https://proxy.golang.org");
            } else {
                command.env("GOPROXY", "off").env("GOSUMDB", "off");
            }
        }
    }
}
