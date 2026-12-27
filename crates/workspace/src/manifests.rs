use crate::WalkedFile;
use rhumbly_core::RelativePath;

const MANIFEST_LIMIT: usize = 256;

/// Manifest paths found in the current workspace.
#[derive(Debug)]
pub struct ManifestDiscovery {
    /// First matching paths in repository-relative order.
    pub paths: Vec<RelativePath>,
    /// More matching paths exist in the walk.
    pub truncated: bool,
}

/// Finds manifests in a sorted, ignore-filtered workspace walk.
pub fn discover_manifests(files: &[WalkedFile]) -> ManifestDiscovery {
    let mut matches = files
        .iter()
        .map(|file| &file.path)
        .filter(|path| is_manifest(path.as_str().rsplit('/').next().unwrap_or_default()));
    ManifestDiscovery {
        paths: matches.by_ref().take(MANIFEST_LIMIT).cloned().collect(),
        truncated: matches.next().is_some(),
    }
}

fn is_manifest(name: &str) -> bool {
    matches!(
        name,
        "Cargo.toml"
            | "composer.json"
            | "package.json"
            | "tsconfig.json"
            | "jsconfig.json"
            | "pyproject.toml"
            | "go.mod"
            | "pom.xml"
            | "build.gradle"
            | "build.gradle.kts"
            | "CMakeLists.txt"
            | "Makefile"
            | "Dockerfile"
    ) || name.ends_with(".csproj")
        || name.ends_with(".sln")
        || (name.ends_with(".yml")
            && (name.starts_with("docker-compose") || name.starts_with("compose")))
}
