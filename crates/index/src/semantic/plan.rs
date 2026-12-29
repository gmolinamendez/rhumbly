use rhumbly_core::Language;
use rhumbly_workspace::WalkedFile;
use std::{path::Path, process::Command};

#[derive(Clone, Copy, Debug)]
pub(super) struct Plan {
    pub language: Language,
    pub detected: bool,
    pub no_config: bool,
}

impl Plan {
    pub fn tool(self) -> &'static str {
        match self.language {
            Language::Rust => "rust-analyzer",
            Language::CSharp => "scip-dotnet",
            Language::Php => "scip-php",
            Language::TypeScript | Language::JavaScript => "scip-typescript",
            Language::Python => "scip-python",
            Language::Go => "scip-go",
        }
    }

    pub fn add_arguments(self, command: &mut Command, root: &Path, output: &Path, network: bool) {
        match self.language {
            Language::Rust => {
                command.args(["scip", "."]);
            }
            Language::CSharp => {
                command.arg("index");
                if !network {
                    command.arg("--skip-dotnet-restore");
                }
            }
            Language::TypeScript => {
                command.arg("index");
            }
            Language::JavaScript => {
                command.args(["index", "jsconfig.json"]);
            }
            Language::Python => {
                command
                    .args(["index", ".", "--project-name"])
                    .arg(root.file_name().unwrap_or(root.as_os_str()));
            }
            Language::Go => {}
            Language::Php => return,
        }
        command
            .arg("--output")
            .arg(rhumbly_core::simplified(output));
    }
}

pub(super) fn detect(files: &[WalkedFile], selected: &[Language]) -> Vec<Plan> {
    let has_root = |name: &str| files.iter().any(|file| file.path.as_str() == name);
    let tsconfig = has_root("tsconfig.json");
    let jsconfig = has_root("jsconfig.json");
    let use_tsconfig =
        tsconfig && (selected.is_empty() || selected.contains(&Language::TypeScript));
    let has_language = |language| {
        files
            .iter()
            .any(|file| rhumbly_core::language_for_path(&file.path) == Some(language))
    };
    Language::ALL
        .into_iter()
        .filter(|language| selected.is_empty() || selected.contains(language))
        .map(|language| {
            let detected = match language {
                Language::Rust => has_root("Cargo.toml"),
                Language::CSharp => files.iter().any(|file| dotnet_manifest(file).is_some()),
                Language::Php => has_root("composer.json"),
                Language::TypeScript => tsconfig,
                Language::JavaScript => jsconfig && !use_tsconfig,
                Language::Python => ["pyproject.toml", "setup.py", "requirements.txt"]
                    .into_iter()
                    .any(has_root),
                Language::Go => has_root("go.mod"),
            };
            let no_config = !tsconfig
                && !jsconfig
                && match language {
                    Language::JavaScript => has_root("package.json") || has_language(language),
                    Language::TypeScript => has_language(language),
                    _ => false,
                };
            Plan {
                language,
                detected,
                no_config,
            }
        })
        .collect()
}

fn dotnet_manifest(file: &WalkedFile) -> Option<bool> {
    let extension = Path::new(file.path.as_str()).extension()?.to_str()?;
    if extension.eq_ignore_ascii_case("csproj") {
        Some(false)
    } else if ["sln", "slnx"]
        .iter()
        .any(|kind| extension.eq_ignore_ascii_case(kind))
    {
        Some(true)
    } else {
        None
    }
}

pub(super) fn add_dotnet_projects(
    command: &mut Command,
    root: &Path,
    files: &[WalkedFile],
) -> std::io::Result<()> {
    let mut remaining = 64_usize * 1024;
    // The upstream default only looks in the working directory. Pass discovered
    // paths explicitly, with solutions first so their projects can be deduplicated.
    for solution in [true, false] {
        for file in files
            .iter()
            .filter(|file| dotnet_manifest(file) == Some(solution))
        {
            let path = root.join(file.path.as_str());
            remaining = remaining
                .checked_sub(path.as_os_str().len() + 1)
                .ok_or_else(|| std::io::Error::other("C# manifest arguments exceed 64 KiB"))?;
            command.arg(rhumbly_core::simplified(&path));
        }
    }
    Ok(())
}
