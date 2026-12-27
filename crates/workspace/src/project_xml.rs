//! Small XML reader for literal MSBuild declarations. DTDs and custom entities are rejected.

use std::{borrow::Cow, ops::Range};

/// Invalid or unsupported literal XML.
#[derive(Debug, thiserror::Error)]
#[error("invalid or unsupported project XML")]
pub struct InvalidXml;

pub struct Tag<'a> {
    pub name: &'a str,
    pub range: Range<usize>,
    pub closing: bool,
    pub empty: bool,
    pub attributes: Vec<(&'a str, Cow<'a, str>)>,
}

impl Tag<'_> {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.as_ref())
    }
}

pub struct Reader<'a> {
    source: &'a str,
    offset: usize,
}

impl<'a> Reader<'a> {
    pub fn new(source: &'a str) -> Self {
        Self { source, offset: 0 }
    }

    pub fn next_tag(&mut self) -> Result<Option<Tag<'a>>, InvalidXml> {
        loop {
            let Some(next) = self.source[self.offset..].find('<') else {
                return Ok(None);
            };
            let start = self.offset + next;
            let tail = &self.source[start..];
            if let Some((prefix, end)) = [("<!--", "-->"), ("<?", "?>"), ("<![CDATA[", "]]>")]
                .into_iter()
                .find(|(prefix, _)| tail.starts_with(prefix))
            {
                let close = tail[prefix.len()..].find(end).ok_or(InvalidXml)?;
                self.offset = start + prefix.len() + close + end.len();
                continue;
            }
            if tail.starts_with("<!") {
                return Err(InvalidXml);
            }
            let mut tag = parse_tag(&tail[1..])?;
            self.offset = start + 1 + tag.range.end;
            tag.range = start..self.offset;
            return Ok(Some(tag));
        }
    }
}

fn parse_tag(input: &str) -> Result<Tag<'_>, InvalidXml> {
    let mut tail = input.strip_prefix('/').unwrap_or(input);
    let closing = tail.len() != input.len();
    let name = take_name(&mut tail)?;
    let mut attributes = Vec::new();
    while !tail.starts_with(['>', '/']) {
        if closing || !tail.starts_with(char::is_whitespace) {
            return Err(InvalidXml);
        }
        tail = tail.trim_start();
        if tail.starts_with(['>', '/']) {
            break;
        }
        let key = take_name(&mut tail)?;
        if attributes.len() >= 128 || attributes.iter().any(|(previous, _)| *previous == key) {
            return Err(InvalidXml);
        }
        let value = tail
            .trim_start()
            .strip_prefix('=')
            .ok_or(InvalidXml)?
            .trim_start();
        let quote = value
            .chars()
            .next()
            .filter(|value| matches!(value, '\'' | '"'))
            .ok_or(InvalidXml)?;
        let (content, rest) = value[1..].split_once(quote).ok_or(InvalidXml)?;
        if content.contains('<') {
            return Err(InvalidXml);
        }
        attributes.push((key, decode(content)?));
        tail = rest;
    }
    let empty = tail.starts_with("/>");
    let rest = tail
        .strip_prefix("/>")
        .or_else(|| tail.strip_prefix('>'))
        .ok_or(InvalidXml)?;
    if empty && closing {
        return Err(InvalidXml);
    }
    Ok(Tag {
        name,
        range: 0..input.len() - rest.len(),
        closing,
        empty,
        attributes,
    })
}

fn take_name<'a>(tail: &mut &'a str) -> Result<&'a str, InvalidXml> {
    let end = tail
        .find(|ch: char| ch.is_whitespace() || matches!(ch, '=' | '/' | '>'))
        .unwrap_or(tail.len());
    let (name, rest) = tail.split_at(end);
    if name.is_empty() || name.contains(['<', '\'', '"', '&']) {
        return Err(InvalidXml);
    }
    *tail = rest;
    Ok(name)
}

pub fn decode(text: &str) -> Result<Cow<'_, str>, InvalidXml> {
    if !text.contains('&') {
        return Ok(Cow::Borrowed(text));
    }
    let mut output = String::with_capacity(text.len());
    let mut remaining = text;
    while let Some((head, tail)) = remaining.split_once('&') {
        output.push_str(head);
        let (entity, rest) = tail.split_once(';').ok_or(InvalidXml)?;
        let character = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            numeric => {
                let value = if let Some(hex) = numeric.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16)
                } else {
                    numeric.strip_prefix('#').ok_or(InvalidXml)?.parse()
                };
                value
                    .ok()
                    .and_then(char::from_u32)
                    .filter(|ch| !ch.is_control())
                    .ok_or(InvalidXml)?
            }
        };
        output.push(character);
        remaining = rest;
    }
    output.push_str(remaining);
    Ok(Cow::Owned(output))
}

/// Visits literal leaf properties within unconditional top-level MSBuild property groups.
pub fn visit_properties(
    source: &str,
    mut visit: impl FnMut(&str, &str, Range<usize>),
) -> Result<(), InvalidXml> {
    if source.len() > 2 * 1024 * 1024 {
        return Err(InvalidXml);
    }
    let mut stack: Vec<Tag<'_>> = Vec::new();
    let mut reader = Reader::new(source);
    let mut root_seen = false;
    for _ in 0..16_384 {
        let Some(tag) = reader.next_tag()? else {
            return if stack.is_empty() && root_seen {
                Ok(())
            } else {
                Err(InvalidXml)
            };
        };
        if tag.closing {
            let open = stack
                .pop()
                .filter(|open| open.name == tag.name)
                .ok_or(InvalidXml)?;
            if let [project, group] = stack.as_slice()
                && project.name == "Project"
                && group.name == "PropertyGroup"
                && group.attr("Condition").is_none()
                && open.attr("Condition").is_none()
            {
                let value = source[open.range.end..tag.range.start].trim();
                if !value.contains(['<', '$', '@', '%']) {
                    let value = decode(value)?;
                    if !value.contains(['<', '$', '@', '%']) {
                        visit(open.name, &value, open.range.start..tag.range.end);
                    }
                }
            }
        } else {
            if stack.is_empty() {
                if root_seen || tag.name != "Project" {
                    return Err(InvalidXml);
                }
                root_seen = true;
            }
            if tag.empty {
                continue;
            }
            if stack.len() == 32 {
                return Err(InvalidXml);
            }
            stack.push(tag);
        }
    }
    Err(InvalidXml)
}

#[cfg(test)]
mod tests {
    use super::visit_properties;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn literal_xml_property_ranges_slice_the_original_declaration(value in "[a-z][a-z0-9.]{0,80}") {
            let property = format!("<TargetFramework>{value}</TargetFramework>");
            let source = format!(
                "<Project><!-- é -->\n<PropertyGroup>{property}</PropertyGroup></Project>"
            );
            let mut found = Vec::new();
            let result = visit_properties(&source, |name, decoded, range| {
                found.push((name.to_owned(), decoded.to_owned(), range));
            });
            prop_assert!(result.is_ok());
            prop_assert_eq!(found.len(), 1);
            let (name, decoded, range) = &found[0];
            prop_assert_eq!(name, "TargetFramework");
            prop_assert_eq!(decoded, &value);
            prop_assert_eq!(source.get(range.clone()), Some(property.as_str()));
        }
    }
}
