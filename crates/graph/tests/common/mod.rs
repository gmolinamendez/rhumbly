use rhumbly_core::{ByteRange, Certainty, ContentHash, Language, RelativePath};
use rhumbly_graph::{Edge, EdgeKind, Evidence, Node, NodeId, NodeKind};

pub fn id(number: usize) -> NodeId {
    NodeId::new(format!("{number:02}")).expect("valid fixture node id")
}

pub fn node(number: usize) -> Node {
    let name = format!("function{number}");
    let module = if number < 2 { "source" } else { "target" };
    Node {
        id: id(number),
        kind: NodeKind::Symbol,
        qualified_name: Some(name.clone()),
        name,
        language: Some(Language::Rust),
        path: Some(RelativePath::new(format!("{module}/nested/mod.rs")).expect("path")),
        file_hash: Some(ContentHash::new([1; 32])),
        byte_range: Some(ByteRange::new(0, 100).expect("range")),
        extractor: Some("fixture-v1".to_owned()),
        certainty: Certainty::Explicit,
        attributes: Default::default(),
    }
}

pub fn edge(
    source: usize,
    target: usize,
    kind: EdgeKind,
    certainty: Certainty,
    offset: u64,
) -> Edge {
    Edge {
        source: id(source),
        target: id(target),
        kind,
        certainty,
        evidence: vec![Evidence {
            path: node(source).path.expect("source path"),
            file_hash: ContentHash::new([1; 32]),
            byte_range: ByteRange::new(offset, offset + 1).expect("evidence range"),
            extractor: "fixture-v1".to_owned(),
            certainty,
        }],
        build_context: None,
    }
}
