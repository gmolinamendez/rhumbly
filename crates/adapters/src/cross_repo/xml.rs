use rhumbly_workspace::project_xml::InvalidXml;
pub(super) use rhumbly_workspace::project_xml::{Reader, Tag, decode};

impl From<InvalidXml> for super::ExtractError {
    fn from(_: InvalidXml) -> Self {
        Self::Invalid
    }
}
