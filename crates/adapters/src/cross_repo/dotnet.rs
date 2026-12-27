use super::{
    ExtractError, FactKind, Sink, local_reference, redact,
    xml::{Reader, Tag, decode},
};
use std::ops::Range;

struct Element<'a> {
    tag: Tag<'a>,
    version: Option<String>,
}

pub(super) fn extract(path: &str, source: &str, sink: &mut Sink<'_>) -> Result<(), ExtractError> {
    let mut reader = Reader::new(source);
    let mut stack: Vec<Element<'_>> = Vec::new();
    let mut project = None;
    let mut has_identity = false;
    while let Some(tag) = reader.next_tag()? {
        if sink.expired() {
            return Ok(());
        }
        if tag.closing {
            let element = stack
                .pop()
                .filter(|item| item.tag.name == tag.name)
                .ok_or(ExtractError::Invalid)?;
            let content = &source[element.tag.range.end..tag.range.start];
            has_identity |= evidence(&element, &mut stack, Some(content), tag.range.end, sink)?;
            continue;
        }
        if stack.is_empty() {
            if project.is_some() || tag.name != "Project" {
                return Err(ExtractError::Invalid);
            }
            project = Some(tag.range.clone());
        }
        let element = Element { tag, version: None };
        if element.tag.empty {
            let end = element.tag.range.end;
            evidence(&element, &mut stack, None, end, sink)?;
        } else {
            if stack.len() >= 64 {
                return Err(ExtractError::Invalid);
            }
            stack.push(element);
        }
    }
    let project = project
        .filter(|_| stack.is_empty())
        .ok_or(ExtractError::Invalid)?;
    if !has_identity
        && let Some(name) = path
            .rsplit('/')
            .next()
            .and_then(|name| name.strip_suffix(".csproj"))
    {
        sink.add(FactKind::Identity, name, project);
    }
    Ok(())
}

fn evidence(
    element: &Element<'_>,
    parents: &mut [Element<'_>],
    content: Option<&str>,
    end: usize,
    sink: &mut Sink<'_>,
) -> Result<bool, ExtractError> {
    let literal = |text: &str| !text.is_empty() && !text.contains(['<', '$', '@', '%']);
    let literal_content = content
        .map(str::trim)
        .filter(|value| literal(value))
        .map(decode)
        .transpose()?;
    let parent = parents.last_mut();
    let parent_name = parent.as_ref().map(|item| item.tag.name);
    let tag = &element.tag;
    let range = tag.range.start..end;
    match (tag.name, parent_name) {
        ("PackageId" | "AssemblyName", Some("PropertyGroup")) => {
            if let Some(name) = literal_content.filter(|name| literal(name)) {
                if let Some(fact) = sink.add(FactKind::Identity, &name, range) {
                    fact.scope = Some(if tag.name == "PackageId" {
                        "package_id"
                    } else {
                        "assembly_name"
                    });
                }
                return Ok(true);
            }
        }
        ("PackageReference" | "ProjectReference", Some("ItemGroup")) => {
            reference(element, range, sink)
        }
        ("Version", Some("PackageReference")) => {
            if let Some(parent) = parent {
                parent.version = literal_content.as_deref().map(redact);
            }
        }
        _ => {}
    }
    Ok(false)
}

fn reference(element: &Element<'_>, range: Range<usize>, sink: &mut Sink<'_>) {
    let tag = &element.tag;
    if let Some(name) = tag.attr("Include")
        && let Some(fact) = sink.add(FactKind::Dependency, name, range)
    {
        if tag.name == "ProjectReference" {
            fact.scope = Some("project");
            local_reference(fact, name);
        } else {
            fact.version = tag
                .attr("Version")
                .map(redact)
                .or_else(|| element.version.clone());
        }
    }
}
