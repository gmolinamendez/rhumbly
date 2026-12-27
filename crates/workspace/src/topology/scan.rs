use super::{
    Budget, MAX_DEPTH, ManifestKind, WorkspaceTopology, join, manifests, safe_path, submodules,
};
use crate::{
    WorkspaceError,
    files::directories::{EntryKind, kind, names},
    walk::secret_rules,
};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use rhumbly_core::RelativePath;
use std::{io, path::Path};

const MAX_ENTRIES: usize = 50_000;

pub(super) fn inspect(report: WorkspaceTopology) -> Result<WorkspaceTopology, WorkspaceError> {
    let mut scan = Scan::new(report, None)?;
    if let Some(root_rules) = scan.rules("") {
        scan.submodules(&root_rules);
        scan.directory("", 0, &mut vec![root_rules]);
    }
    scan.report
        .manifests
        .sort_unstable_by(|a, b| a.path.cmp(&b.path));
    scan.report.nested_repositories.sort_unstable();
    scan.report.truncated = scan.budget.truncated;
    Ok(scan.report)
}

/// Lists eligible inputs with the same bounded ignore processing as topology.
pub(crate) fn list_files(
    root: &Path,
    select: fn(&str) -> bool,
) -> Result<(Vec<RelativePath>, Budget), WorkspaceError> {
    let report = WorkspaceTopology {
        root: root.to_owned(),
        git: None,
        submodules: Vec::new(),
        nested_repositories: Vec::new(),
        manifests: Vec::new(),
        truncated: false,
    };
    let mut files = FileSelection {
        select,
        paths: Vec::new(),
    };
    let mut scan = Scan::new(report, Some(&mut files))?;
    if let Some(rules) = scan.rules("") {
        scan.directory("", 0, &mut vec![rules]);
    }
    let budget = scan.budget;
    files.paths.sort_unstable();
    Ok((files.paths, budget))
}

struct FileSelection {
    select: fn(&str) -> bool,
    paths: Vec<RelativePath>,
}

struct Scan<'a> {
    files: Option<&'a mut FileSelection>,
    report: WorkspaceTopology,
    secrets: Gitignore,
    budget: Budget,
    entries: usize,
}

impl<'files> Scan<'files> {
    fn new(
        report: WorkspaceTopology,
        files: Option<&'files mut FileSelection>,
    ) -> Result<Self, WorkspaceError> {
        Ok(Self {
            secrets: secret_rules(&report.root)?,
            report,
            files,
            budget: Budget::default(),
            entries: MAX_ENTRIES,
        })
    }

    fn directory(&mut self, relative: &str, depth: usize, rules: &mut Vec<Rules>) {
        if depth == MAX_DEPTH {
            self.budget.truncated = true;
            return;
        }
        let Ok(Some(children)) = names(&self.report.root, relative, &mut self.entries) else {
            self.budget.truncated = true;
            return;
        };
        for name in children {
            if matches!(name.as_str(), ".git" | ".rhumbly") {
                continue;
            }
            let Some(path) = safe_path(&join(relative, &name)) else {
                self.budget.truncated = true;
                continue;
            };
            let Some(kind) = self.entry(relative, &name) else {
                continue;
            };
            let is_dir = kind == EntryKind::Directory;
            if !self.allowed(path.as_str(), is_dir, rules.iter()) {
                continue;
            }
            if is_dir {
                if self.files.is_none()
                    && self.git_marker(path.as_str())
                    && self.budget.admit(path.as_str().len())
                {
                    self.report.nested_repositories.push(path.clone());
                }
                if let Some(child_rules) = self.rules(path.as_str()) {
                    rules.push(child_rules);
                    self.directory(path.as_str(), depth + 1, rules);
                    rules.pop();
                }
            } else if kind == EntryKind::File {
                if let Some(files) = &mut self.files {
                    if (files.select)(path.as_str()) {
                        files.paths.push(path);
                    }
                } else {
                    self.manifest(path, &name);
                }
            }
        }
    }

    fn manifest(&mut self, path: rhumbly_core::RelativePath, name: &str) {
        let Some(kind) = ManifestKind::of(name) else {
            return;
        };
        let manifest = manifests::inspect(&self.report.root, path, kind, &mut self.budget);
        let size = manifest.path.as_str().len()
            + manifest.members.iter().map(String::len).sum::<usize>()
            + manifest.members.len() * 16
            + manifest
                .sdk
                .iter()
                .map(|(name, value)| name.len() + value.len() + 16)
                .sum::<usize>();
        if self.budget.admit(size) {
            self.report.manifests.push(manifest);
        }
    }

    fn entry(&mut self, parent: &str, name: &str) -> Option<EntryKind> {
        match kind(&self.report.root, parent, name) {
            Ok(kind) => Some(kind),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(_) => {
                self.budget.truncated = true;
                None
            }
        }
    }

    fn git_marker(&mut self, parent: &str) -> bool {
        matches!(
            self.entry(parent, ".git"),
            Some(EntryKind::Directory | EntryKind::File)
        )
    }

    fn submodules(&mut self, rules: &Rules) {
        let Some(path) = safe_path(".gitmodules") else {
            return;
        };
        if !self.allowed(path.as_str(), false, std::iter::once(rules)) {
            return;
        }
        let Some(bytes) = self.budget.read(&self.report.root, &path) else {
            return;
        };
        let Some(modules) = submodules::parse(&bytes) else {
            self.budget.truncated = true;
            return;
        };
        for mut module in modules {
            if self.budget.records == super::MAX_RECORDS {
                self.budget.truncated = true;
                break;
            }
            if let Some(present) = self.module_presence(module.path.as_str(), rules)
                && self
                    .budget
                    .admit(module.path.as_str().len() + module.name.len())
            {
                module.present = present;
                module.initialized = present && self.git_marker(module.path.as_str());
                self.report.submodules.push(module);
            }
        }
    }

    fn module_presence(&mut self, relative: &str, root_rules: &Rules) -> Option<bool> {
        if relative.split('/').count() > MAX_DEPTH {
            self.budget.truncated = true;
            return None;
        }
        let mut rules = Vec::new();
        let mut parent = String::new();
        let mut present = true;
        for name in relative.split('/') {
            let path = join(&parent, name);
            if !self.allowed(&path, true, std::iter::once(root_rules).chain(&rules)) {
                return None;
            }
            if present {
                present = match kind(&self.report.root, &parent, name) {
                    Ok(EntryKind::Directory) => true,
                    Ok(_) => return None,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => false,
                    Err(_) => {
                        self.budget.truncated = true;
                        return None;
                    }
                };
            }
            parent = path;
            if present && parent != relative {
                rules.push(self.rules(&parent)?);
            }
        }
        Some(present)
    }

    fn rules(&mut self, relative: &str) -> Option<Rules> {
        Some(Rules {
            rhumbly: self.read_rules(relative, ".rhumblyignore")?,
            git: self.read_rules(relative, ".gitignore")?,
        })
    }

    fn read_rules(&mut self, relative: &str, name: &str) -> Option<Gitignore> {
        match kind(&self.report.root, relative, name) {
            Ok(EntryKind::File) => {}
            Ok(_) => return Some(Gitignore::empty()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Some(Gitignore::empty());
            }
            Err(_) => {
                self.budget.truncated = true;
                return None;
            }
        }
        let path = safe_path(&join(relative, name))?;
        let Some(bytes) = self.budget.read(&self.report.root, &path) else {
            self.budget.truncated = true;
            return None;
        };
        let source = self.report.root.join(path.as_str());
        let mut builder = GitignoreBuilder::new(self.report.root.join(relative));
        let text = String::from_utf8_lossy(&bytes);
        for line in text.trim_start_matches('\u{feff}').lines() {
            self.budget.truncated |= builder.add_line(Some(source.clone()), line).is_err();
        }
        let rules = builder.build().ok();
        self.budget.truncated |= rules.is_none();
        rules
    }

    fn allowed<'a>(
        &self,
        relative: &str,
        is_dir: bool,
        rules: impl DoubleEndedIterator<Item = &'a Rules> + Clone,
    ) -> bool {
        let full = self.report.root.join(relative);
        !self.secrets.matched(&full, is_dir).is_ignore() && !ignored(&full, is_dir, rules)
    }
}

struct Rules {
    rhumbly: Gitignore,
    git: Gitignore,
}

fn ignored<'a>(
    path: &Path,
    is_dir: bool,
    rules: impl DoubleEndedIterator<Item = &'a Rules> + Clone,
) -> bool {
    rules
        .clone()
        .rev()
        .map(|rules| rules.rhumbly.matched(path, is_dir))
        .chain(rules.rev().map(|rules| rules.git.matched(path, is_dir)))
        .find(|matched| !matched.is_none())
        .is_some_and(|matched| matched.is_ignore())
}
