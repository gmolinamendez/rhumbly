use super::{MAX_FILE_BYTES, MAX_PATH_BYTES, safe_path};
use rhumbly_core::RelativePath;
use serde::Serialize;

/// A declaration in the root's .gitmodules file. The URL is omitted.
#[derive(Debug, Serialize)]
pub struct Submodule {
    pub name: String,
    pub path: RelativePath,
    pub present: bool,
    pub initialized: bool,
}

pub(super) fn parse(bytes: &[u8]) -> Option<Vec<Submodule>> {
    if bytes.len() as u64 > MAX_FILE_BYTES || bytes.contains(&0) {
        return None;
    }
    let config = gix_config::File::from_bytes_no_includes(
        bytes,
        gix_config::file::Metadata::api(),
        Default::default(),
    )
    .ok()?;
    let mut modules: Vec<_> = config
        .sections_by_name("submodule")
        .into_iter()
        .flatten()
        .filter_map(|section| {
            let header = section.header();
            let name = std::str::from_utf8(header.subsection_name()?).ok()?;
            let path = section.value("path")?;
            let path = safe_path(std::str::from_utf8(&path).ok()?)?;
            if name.is_empty() || name.len() > MAX_PATH_BYTES || name.chars().any(char::is_control)
            {
                return None;
            }
            Some(Submodule {
                name: name.to_owned(),
                path,
                present: false,
                initialized: false,
            })
        })
        .collect();
    modules.sort_unstable_by(|a, b| (&a.path, &a.name).cmp(&(&b.path, &b.name)));
    modules.dedup_by(|a, b| a.path == b.path && a.name == b.name);
    Some(modules)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn arbitrary_bytes_produce_only_safe_paths(bytes in prop::collection::vec(any::<u8>(), 0..4096)) {
            if let Some(modules) = parse(&bytes) {
                for module in &modules {
                    let validated = safe_path(module.path.as_str());
                    prop_assert_eq!(validated.as_ref(), Some(&module.path));
                }
                prop_assert!(modules.windows(2).all(|pair| {
                    (&pair[0].path, &pair[0].name) < (&pair[1].path, &pair[1].name)
                }), "submodule declarations must be sorted and unique");
            }
        }
    }
}
