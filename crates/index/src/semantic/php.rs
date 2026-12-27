use super::SemanticError;
use rhumbly_core::RelativePath;
use rhumbly_workspace::{WalkLimits, WalkedFile, open_regular_file};
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

pub(super) fn php_copy(
    root: &Path,
    copy: &Path,
    files: &[WalkedFile],
    limits: &WalkLimits,
) -> Result<(), SemanticError> {
    fs::create_dir(copy)?;
    let mut budget = CopyBudget {
        files: limits.max_files,
        bytes: limits.max_total_bytes,
    };
    for file in files {
        let name = file.path.as_str();
        if name != "index.scip" && !name.starts_with("vendor/") {
            budget.copy(root, copy, &file.path)?;
        }
    }
    let vendor = root.join("vendor");
    if vendor
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.is_dir())
    {
        fs::create_dir(copy.join("vendor"))?;
        copy_vendor(
            root,
            copy,
            Path::new("vendor"),
            limits.max_depth,
            &mut budget,
        )?;
    }
    Ok(())
}

fn copy_vendor(
    root: &Path,
    copy: &Path,
    directory: &Path,
    depth: usize,
    budget: &mut CopyBudget,
) -> Result<(), SemanticError> {
    let depth = depth.checked_sub(1).ok_or(SemanticError::SourceLimit)?;
    for entry in fs::read_dir(root.join(directory))? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let path = directory.join(entry.file_name());
        if file_type.is_dir() {
            budget.take_entry()?;
            fs::create_dir(copy.join(&path))?;
            copy_vendor(root, copy, &path, depth, budget)?;
        } else if file_type.is_file() {
            let relative = path.to_str().ok_or(SemanticError::SourceLimit)?;
            let relative = super::source::relative(relative)?;
            budget.copy(root, copy, &relative)?;
        }
    }
    Ok(())
}

struct CopyBudget {
    files: usize,
    bytes: u64,
}

impl CopyBudget {
    fn take_entry(&mut self) -> Result<(), SemanticError> {
        self.files = self
            .files
            .checked_sub(1)
            .ok_or(SemanticError::SourceLimit)?;
        Ok(())
    }

    fn copy(
        &mut self,
        root: &Path,
        copy: &Path,
        relative: &RelativePath,
    ) -> Result<(), SemanticError> {
        self.take_entry()?;
        let source = open_regular_file(root, relative)?
            .ok_or_else(|| SemanticError::UnsupportedSource(relative.clone()))?;
        let path = copy.join(relative.as_str());
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut destination = fs::File::create_new(path)?;
        let count = io::copy(
            &mut source.take(self.bytes.saturating_add(1)),
            &mut destination,
        )?;
        self.bytes = self
            .bytes
            .checked_sub(count)
            .ok_or(SemanticError::SourceLimit)?;
        Ok(())
    }
}
