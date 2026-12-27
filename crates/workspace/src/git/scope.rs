use crate::{Workspace, WorkspaceError, open_regular_file, walk::secret_rules};
use ignore::{
    Match,
    gitignore::{Gitignore, GitignoreBuilder},
};
use rhumbly_core::RelativePath;
use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path, PathBuf},
};

/// Applies current workspace exclusions to paths that no longer exist in the worktree.
pub struct DeletedScope<'a> {
    root: &'a Path,
    secrets: Gitignore,
    global: Gitignore,
    exclude: Gitignore,
    rules: BTreeMap<PathBuf, DirectoryRules>,
}

struct DirectoryRules {
    rhumbly: Gitignore,
    git: Gitignore,
    exclude: Gitignore,
}

impl<'a> DeletedScope<'a> {
    pub fn new(workspace: &'a Workspace, base: &super::BaseTree) -> Result<Self, WorkspaceError> {
        let root = workspace.root.as_path();
        let (global, _) = GitignoreBuilder::new(root).build_global();
        let mut exclude = GitignoreBuilder::new(root);
        let git_dir = base.repository.common_dir();
        if let Ok(path) = RelativePath::new("info/exclude")
            && let Ok(Some(file)) = open_regular_file(git_dir, &path)
        {
            add_rules(&mut exclude, &git_dir.join(path.as_str()), file);
        }
        Ok(Self {
            root,
            secrets: secret_rules(root)?,
            global,
            exclude: exclude.build()?,
            rules: BTreeMap::new(),
        })
    }

    /// Checks rules for every ancestor. A pruned directory cannot re-include its children.
    pub fn includes(&mut self, path: &RelativePath) -> bool {
        let full = self.root.join(path.as_str());
        let mut ancestors: Vec<_> = full
            .ancestors()
            .take_while(|path| *path != self.root)
            .collect();
        ancestors.reverse();
        for (index, candidate) in ancestors.iter().enumerate() {
            let is_dir = index + 1 < ancestors.len();
            if self.secrets.matched(candidate, is_dir).is_ignore()
                || self.ignored(candidate, is_dir)
            {
                return false;
            }
        }
        true
    }

    fn ignored(&mut self, path: &Path, is_dir: bool) -> bool {
        let parents = path
            .parent()
            .into_iter()
            .flat_map(Path::ancestors)
            .take_while(|parent| parent.starts_with(self.root));
        let mut git_match = Match::None;
        let mut exclude_match = Match::None;
        for parent in parents {
            let rules = self
                .rules
                .entry(parent.to_owned())
                .or_insert_with(|| DirectoryRules {
                    rhumbly: read_rules(self.root, parent, ".rhumblyignore"),
                    git: read_rules(self.root, parent, ".gitignore"),
                    exclude: if parent == self.root {
                        Gitignore::empty()
                    } else {
                        read_rules(self.root, parent, ".git/info/exclude")
                    },
                });
            let rhumbly_match = rules.rhumbly.matched(path, is_dir);
            if !rhumbly_match.is_none() {
                return rhumbly_match.is_ignore();
            }
            if git_match.is_none() {
                git_match = rules.git.matched(path, is_dir).map(|_| ());
            }
            if exclude_match.is_none() {
                exclude_match = rules.exclude.matched(path, is_dir).map(|_| ());
            }
        }
        for result in [
            git_match,
            exclude_match,
            self.exclude.matched(path, is_dir).map(|_| ()),
        ] {
            if !result.is_none() {
                return result.is_ignore();
            }
        }
        self.global.matched(path, is_dir).is_ignore()
    }
}

fn read_rules(root: &Path, dir: &Path, name: &str) -> Gitignore {
    let mut builder = GitignoreBuilder::new(dir);
    let source = dir.join(name);
    if let Ok(relative) = source.strip_prefix(root)
        && let Some(relative) = relative.to_str()
        && let Ok(path) = RelativePath::new(relative.replace(std::path::MAIN_SEPARATOR, "/"))
        && let Ok(Some(file)) = open_regular_file(root, &path)
    {
        add_rules(&mut builder, &source, file);
    }
    builder.build().unwrap_or_else(|_| Gitignore::empty())
}

fn add_rules(builder: &mut GitignoreBuilder, source: &Path, mut file: std::fs::File) {
    let mut rules = String::new();
    let limit = crate::WalkLimits::default().max_file_bytes;
    if (&mut file)
        .take(limit + 1)
        .read_to_string(&mut rules)
        .is_ok()
        && rules.len() as u64 <= limit
    {
        for line in rules.trim_start_matches('\u{feff}').lines() {
            let _ = builder.add_line(Some(source.to_owned()), line);
        }
    }
}
