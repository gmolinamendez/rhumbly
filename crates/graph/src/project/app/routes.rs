use crate::project::{dependencies::DependencyTrees, workspace::read_verified};
use rhumbly_adapters::application::{AppFact, routes::RouteLinks};
use rhumbly_core::RelativePath;
use rhumbly_store::FileRecord;
use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, Instant},
};

const MAX_PASS_TIME: Duration = Duration::from_secs(10);

/// ASP.NET route groups joined over all C# files of the generation.
pub(in crate::project) struct RouteFiles<'a> {
    indices: BTreeMap<&'a RelativePath, usize>,
    links: RouteLinks,
    /// The pass ran out of time, so another build may resolve more routes.
    pub(in crate::project) timed_out: bool,
}

impl<'a> RouteFiles<'a> {
    /// A file that cannot be read leaves the routes that depend on callers unresolved.
    pub(in crate::project) fn read(
        root: &Path,
        files: &'a [FileRecord],
        dependencies: &DependencyTrees,
    ) -> Self {
        let files: Vec<_> = files
            .iter()
            .filter(|file| file.path.as_str().ends_with(".cs") && dependencies.includes(&file.path))
            .collect();
        let deadline = Instant::now() + MAX_PASS_TIME;
        let (links, unread) = RouteLinks::read(files.len(), deadline, |index, buffer| {
            let file = files[index];
            file.content_hash
                .is_some_and(|hash| read_verified(root, file, &hash, buffer))
        });
        Self {
            indices: files
                .iter()
                .enumerate()
                .map(|(index, file)| (&file.path, index))
                .collect(),
            links,
            timed_out: unread.is_some() && Instant::now() >= deadline,
        }
    }

    pub(super) fn settle(&mut self, path: &RelativePath, fact: &mut AppFact) {
        if let Some(&index) = self.indices.get(path) {
            self.links.settle(index, fact);
        }
    }
}
