use rhumbly_core::RelativePath;
use rhumbly_store::FileRecord;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct DependencyTrees(pub(super) BTreeSet<String>);

impl DependencyTrees {
    pub(super) fn find(files: &[FileRecord], include: bool) -> Self {
        if include {
            return Self::default();
        }

        let mut vendor_owners = BTreeSet::new();
        let mut npm_owners = BTreeSet::new();
        for file in files.iter().filter(|file| file.content_hash.is_some()) {
            if let Some((directory, name)) = file.path.as_str().rsplit_once('/') {
                match name {
                    "composer.json" | "go.mod" => {
                        vendor_owners.insert(directory);
                    }
                    "package.json" => {
                        npm_owners.insert(directory);
                    }
                    _ => {}
                }
            }
        }

        let mut roots = BTreeSet::new();
        for file in files {
            if let Some(root) = directories(&file.path)
                .filter(|path| match path.rsplit_once('/') {
                    None => matches!(*path, "vendor" | "node_modules"),
                    Some((parent, "vendor")) => vendor_owners.contains(parent),
                    Some((parent, "node_modules")) => npm_owners.contains(parent),
                    _ => false,
                })
                .last()
                && !roots.contains(root)
            {
                roots.insert(root.to_owned());
            }
        }
        Self(roots)
    }

    pub(super) fn includes(&self, path: &RelativePath) -> bool {
        self.0.is_empty() || !directories(path).any(|directory| self.0.contains(directory))
    }
}

fn directories(path: &RelativePath) -> impl Iterator<Item = &str> {
    std::iter::successors(path.as_str().rsplit_once('/'), |(parent, _)| {
        parent.rsplit_once('/')
    })
    .map(|(parent, _)| parent)
}
