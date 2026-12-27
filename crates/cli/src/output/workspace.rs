use super::{Output, escaped};
use rhumbly_workspace::{WorkspaceTopology, WorktreeKind};
use std::{fmt, io::Write};

impl<W: Write> Output<W> {
    pub(crate) fn workspace(&mut self, report: &WorkspaceTopology) -> anyhow::Result<()> {
        self.emit(
            "rhumbly.workspace.v1",
            report,
            format_args!("{}", Compact(report)),
        )
    }
}

struct Compact<'a>(&'a WorkspaceTopology);

impl fmt::Display for Compact<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let report = self.0;
        write!(
            out,
            "workspace: {}",
            escaped(&report.root.to_string_lossy())
        )?;
        if let Some(git) = &report.git {
            let kind = match git.kind {
                WorktreeKind::Main => "git main",
                WorktreeKind::Linked => "git linked",
            };
            let revision = git.revision.as_ref().map_or("unborn", |rev| rev.as_str());
            write!(out, "  {kind}  {revision}")?;
        } else {
            write!(out, "  plain")?;
        }
        if report.truncated {
            write!(out, "  truncated")?;
        }
        for module in &report.submodules {
            let state = match (module.present, module.initialized) {
                (_, true) => "initialized",
                (true, false) => "present",
                (false, false) => "absent",
            };
            write!(
                out,
                "\n  submodule {}  {}  {state}",
                escaped(module.path.as_str()),
                escaped(&module.name)
            )?;
        }
        for path in &report.nested_repositories {
            write!(out, "\n  nested git {}", escaped(path.as_str()))?;
        }
        for manifest in &report.manifests {
            write!(
                out,
                "\n  {:?} {}",
                manifest.kind,
                escaped(manifest.path.as_str())
            )?;
            for (name, value) in &manifest.sdk {
                write!(out, "\n    sdk {} {}", escaped(name), escaped(value))?;
            }
            for member in &manifest.members {
                write!(out, "\n    member {}", escaped(member))?;
            }
        }
        Ok(())
    }
}
