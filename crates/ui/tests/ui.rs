#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_index::{WalkLimits, index, init};
use rhumbly_ui::{UiConfig, UiError, UiServer, http::CSP_HEADER};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
};
use tempfile::tempdir;

struct HttpReply {
    status: u16,
    headers: BTreeMap<String, String>,
    body: String,
}

fn send_raw(addr: SocketAddr, request: &str) -> HttpReply {
    let mut stream = TcpStream::connect(addr).expect("connect loopback");
    stream
        .write_all(request.as_bytes())
        .expect("write HTTP request");
    stream.flush().expect("flush request");

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read HTTP response");
    let text = String::from_utf8(raw).expect("UTF-8 HTTP response");
    let (head, body) = text.split_once("\r\n\r\n").expect("HTTP head/body split");
    let mut lines = head.split("\r\n");
    let status_line = lines.next().expect("status line");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse()
        .expect("numeric status");
    let mut headers = BTreeMap::new();
    for line in lines {
        let (name, value) = line.split_once(':').expect("header colon");
        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
    }
    HttpReply {
        status,
        headers,
        body: body.to_owned(),
    }
}

fn get_with_auth(addr: SocketAddr, path: &str, token: Option<&str>) -> HttpReply {
    let mut req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n");
    if let Some(tok) = token {
        req.push_str(&format!("Authorization: Bearer {tok}\r\n"));
    }
    req.push_str("Connection: close\r\n\r\n");
    send_raw(addr, &req)
}

fn assert_security_headers(reply: &HttpReply) {
    assert_eq!(
        reply
            .headers
            .get("content-security-policy")
            .map(String::as_str),
        Some(CSP_HEADER)
    );
    assert_eq!(
        reply
            .headers
            .get("x-content-type-options")
            .map(String::as_str),
        Some("nosniff")
    );
    assert_eq!(
        reply.headers.get("x-frame-options").map(String::as_str),
        Some("DENY")
    );
    assert_eq!(
        reply.headers.get("referrer-policy").map(String::as_str),
        Some("no-referrer")
    );
    assert_eq!(
        reply.headers.get("cache-control").map(String::as_str),
        Some("no-store")
    );
}

fn create_indexed_repo() -> tempfile::TempDir {
    let dir = tempdir().expect("create temp repo");
    let root = dir.path();
    fs::create_dir_all(root.join("src/util")).expect("create src/util");
    fs::create_dir_all(root.join("src/app")).expect("create src/app");
    fs::write(
        root.join("src/util/math.rs"),
        "pub trait Adder {\n    fn add(&self, x: i32) -> i32;\n}\n\npub struct Calc;\n\npub fn helper(v: i32) -> i32 {\n    v + 1\n}\n",
    )
    .expect("write math.rs");
    fs::write(
        root.join("src/app/runner.rs"),
        "use crate::util::math::helper;\n\npub fn run() -> i32 {\n    helper(41)\n}\n",
    )
    .expect("write runner.rs");
    init(root).expect("init index");
    index(root, &WalkLimits::default()).expect("index repo");
    dir
}

#[test]
fn rejects_non_loopback_bind_addresses_at_constructor_level() {
    let dir = tempdir().expect("tempdir");
    let wildcard: SocketAddr = "0.0.0.0:8080".parse().expect("addr");
    let v6_loopback: SocketAddr = "[::1]:8080".parse().expect("addr");
    let lan: SocketAddr = "192.168.1.10:8080".parse().expect("addr");

    for addr in [wildcard, v6_loopback, lan] {
        let err = UiConfig::with_bind_addr(dir.path().to_path_buf(), addr)
            .expect_err("non-127.0.0.1 bind must fail");
        assert!(matches!(err, UiError::NonLoopbackAddress(rejected) if rejected == addr));
    }
}

#[test]
fn loopback_bind_ephemeral_port_and_clean_shutdown() {
    let repo = create_indexed_repo();
    let config = UiConfig::new(repo.path().to_path_buf(), 0);
    let server = UiServer::bind(config).expect("bind 127.0.0.1:0");
    let addr = server.local_addr();
    assert_eq!(addr.ip(), Ipv4Addr::LOCALHOST);
    assert_ne!(addr.port(), 0);

    let mut handle = server.start().expect("start server");
    let token = handle.token().as_str().to_owned();
    assert_eq!(token.len(), 64);

    let reply = get_with_auth(addr, "/api/health", Some(&token));
    assert_eq!(reply.status, 200);
    handle.shutdown();
    assert!(
        TcpStream::connect(addr).is_err(),
        "listener must be closed after shutdown"
    );
}

#[test]
fn unauthenticated_api_endpoints_and_query_tokens_return_401() {
    let repo = create_indexed_repo();
    let server = UiServer::bind(UiConfig::new(repo.path().to_path_buf(), 0)).expect("bind");
    let mut handle = server.start().expect("start");
    let addr = handle.local_addr();
    let valid_token = handle.token().as_str().to_owned();

    for path in [
        "/api/health",
        "/api/graph?mode=aggregated",
        "/api/evidence?path=src/util/math.rs&start=0&end=10",
    ] {
        let no_auth = get_with_auth(addr, path, None);
        assert_eq!(no_auth.status, 401, "missing auth on {path}");
        assert_security_headers(&no_auth);

        let bad_auth = get_with_auth(addr, path, Some("0000"));
        assert_eq!(bad_auth.status, 401, "wrong token on {path}");
        assert_security_headers(&bad_auth);
    }

    let query_token_path = format!("/api/health?token={valid_token}");
    let query_token_reply = get_with_auth(addr, &query_token_path, Some(&valid_token));
    assert_eq!(
        query_token_reply.status, 401,
        "API must reject tokens passed in query string"
    );
    assert_security_headers(&query_token_reply);

    handle.shutdown();
}

#[test]
fn non_get_requests_return_405_with_security_headers() {
    let repo = create_indexed_repo();
    let server = UiServer::bind(UiConfig::new(repo.path().to_path_buf(), 0)).expect("bind");
    let mut handle = server.start().expect("start");
    let addr = handle.local_addr();

    for method in ["POST", "PUT", "DELETE", "PATCH", "HEAD"] {
        let raw = format!(
            "{method} /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
        );
        let reply = send_raw(addr, &raw);
        assert_eq!(reply.status, 405, "{method} should return 405");
        assert_eq!(reply.headers.get("allow").map(String::as_str), Some("GET"));
        assert_security_headers(&reply);
    }

    handle.shutdown();
}

#[test]
fn offline_assets_serve_csp_clean_and_security_headers_on_all_routes() {
    let repo = create_indexed_repo();
    let server = UiServer::bind(UiConfig::new(repo.path().to_path_buf(), 0)).expect("bind");
    let mut handle = server.start().expect("start");
    let addr = handle.local_addr();
    let token = handle.token().as_str().to_owned();

    let html = get_with_auth(addr, "/", None);
    assert_eq!(html.status, 200);
    assert_security_headers(&html);
    assert!(html.body.contains("<svg id=\"graph-svg\""));
    assert!(!html.body.contains("http://") && !html.body.contains("https://"));
    assert!(!html.body.contains("<style"));
    assert!(!html.body.contains("onclick="));

    let js = get_with_auth(addr, "/app.js", None);
    assert_eq!(js.status, 200);
    assert_security_headers(&js);
    assert!(js.body.contains("Authorization"));

    let css = get_with_auth(addr, "/style.css", None);
    assert_eq!(css.status, 200);
    assert_security_headers(&css);

    let health = get_with_auth(addr, "/api/health", Some(&token));
    assert_eq!(health.status, 200);
    assert_security_headers(&health);
    let health_json: Value = serde_json::from_str(&health.body).expect("health JSON");
    assert_eq!(health_json["freshness"], "fresh");
    assert_eq!(health_json["counts"]["files"], 2);
    assert!(health_json["counts"]["symbols"].as_u64().expect("symbols") >= 4);
    assert!(health_json["counts"]["references"].as_u64().expect("refs") >= 1);

    handle.shutdown();
}

#[test]
fn aggregated_and_detailed_graph_preserve_provenance_and_never_promote_certainty() {
    let repo = create_indexed_repo();
    let server = UiServer::bind(UiConfig::new(repo.path().to_path_buf(), 0)).expect("bind");
    let mut handle = server.start().expect("start");
    let addr = handle.local_addr();
    let token = handle.token().as_str().to_owned();

    let agg1 = get_with_auth(addr, "/api/graph?mode=aggregated", Some(&token));
    let agg2 = get_with_auth(addr, "/api/graph?mode=aggregated", Some(&token));
    assert_eq!(agg1.status, 200);
    assert_eq!(
        agg1.body, agg2.body,
        "aggregated graph must be deterministic"
    );
    assert_security_headers(&agg1);

    let agg_json: Value = serde_json::from_str(&agg1.body).expect("agg JSON");
    assert_eq!(agg_json["mode"], "aggregated");
    assert_eq!(agg_json["freshness"], "fresh");
    let agg_nodes = agg_json["nodes"].as_array().expect("agg nodes");
    assert_eq!(agg_nodes.len(), 2);
    let agg_edges = agg_json["edges"].as_array().expect("agg edges");
    assert!(
        !agg_edges.is_empty(),
        "expected aggregated call edge src/app -> src/util"
    );
    for edge in agg_edges {
        assert_eq!(edge["certainty"], "candidate");
        assert!(
            edge["certainty_counts"]["candidate"]
                .as_u64()
                .expect("count")
                >= 1
        );
        assert!(
            edge["edge_kind_counts"]["calls"]
                .as_u64()
                .expect("calls count")
                >= 1
        );
    }

    let det = get_with_auth(
        addr,
        "/api/graph?mode=detailed&max_nodes=9999&max_edges=9999",
        Some(&token),
    );
    assert_eq!(det.status, 200);
    let det_json: Value = serde_json::from_str(&det.body).expect("detailed JSON");
    assert_eq!(det_json["limits"]["max_nodes"], 500);
    assert_eq!(det_json["limits"]["max_edges"], 2000);
    let edges = det_json["edges"].as_array().expect("detailed edges");
    let call_edges: Vec<&Value> = edges.iter().filter(|e| e["kind"] == "calls").collect();
    assert!(
        !call_edges.is_empty(),
        "expected candidate call edge run -> helper"
    );
    for call_edge in call_edges {
        assert_eq!(call_edge["certainty"], "candidate");
        assert_eq!(call_edge["provenance"]["certainty"], "candidate");
        assert!(call_edge["provenance"]["file_hash"].as_str().is_some());
        assert!(call_edge["provenance"]["range"]["start"].as_u64().is_some());
        assert!(call_edge["provenance"]["extractor"].as_str().is_some());
    }

    // Verified static filter must NOT promote candidate or explicit edges.
    let verified_only = get_with_auth(
        addr,
        "/api/graph?mode=detailed&min_certainty=verified_static",
        Some(&token),
    );
    assert_eq!(verified_only.status, 200);
    let verified_json: Value = serde_json::from_str(&verified_only.body).expect("verified JSON");
    assert_eq!(
        verified_json["edges"].as_array().expect("edges").len(),
        0,
        "structural facts must never be promoted to verified_static"
    );

    // Prefix filter restricts nodes to src/util.
    let filtered = get_with_auth(
        addr,
        "/api/graph?mode=detailed&prefix=src/util",
        Some(&token),
    );
    let filtered_json: Value = serde_json::from_str(&filtered.body).expect("filtered JSON");
    for node in filtered_json["nodes"].as_array().expect("nodes") {
        let path = node["path"].as_str().expect("path");
        assert!(path.starts_with("src/util"), "unexpected path {path}");
    }

    handle.shutdown();
}

#[test]
fn evidence_rejects_traversal_and_verifies_blake3_hash() {
    let repo = create_indexed_repo();
    let server = UiServer::bind(UiConfig::new(repo.path().to_path_buf(), 0)).expect("bind");
    let mut handle = server.start().expect("start");
    let addr = handle.local_addr();
    let token = handle.token().as_str().to_owned();

    // Path traversal via raw `..` and percent-encoded `..%2F` must be rejected with 400.
    for bad_path in ["../Cargo.toml", "src/../../etc/passwd", "..%2Fsecret"] {
        let reply = get_with_auth(
            addr,
            &format!("/api/evidence?path={bad_path}&start=0&end=10"),
            Some(&token),
        );
        assert_eq!(reply.status, 400, "traversal {bad_path} must return 400");
        assert_security_headers(&reply);
    }

    // Valid indexed file returns hash-verified snippet.
    let valid = get_with_auth(
        addr,
        "/api/evidence?path=src/app/runner.rs&start=0&end=60",
        Some(&token),
    );
    assert_eq!(valid.status, 200);
    assert_security_headers(&valid);
    let ev_json: Value = serde_json::from_str(&valid.body).expect("evidence JSON");
    assert_eq!(ev_json["freshness"], "fresh");
    assert_eq!(ev_json["certainty"], "explicit");
    assert!(
        ev_json["snippet"]
            .as_str()
            .expect("snippet")
            .contains("pub fn run")
    );

    // Out-of-bounds range is rejected with 400.
    let oob = get_with_auth(
        addr,
        "/api/evidence?path=src/app/runner.rs&start=0&end=99999",
        Some(&token),
    );
    assert_eq!(oob.status, 400);

    // Modify the file on disk without reindexing -> hash mismatch must refuse snippet (409).
    fs::write(
        repo.path().join("src/app/runner.rs"),
        "// tampered content outside index\n",
    )
    .expect("tamper file");
    let tampered = get_with_auth(
        addr,
        "/api/evidence?path=src/app/runner.rs&start=0&end=10",
        Some(&token),
    );
    assert_eq!(tampered.status, 409, "hash mismatch must be rejected");
    assert_security_headers(&tampered);

    #[cfg(unix)]
    {
        let link_target = repo.path().join("outside.txt");
        fs::write(&link_target, "secret").expect("write outside");
        let link_path = repo.path().join("src/app/link.rs");
        std::os::unix::fs::symlink(&link_target, &link_path).expect("create symlink");
        let symlink_reply = get_with_auth(
            addr,
            "/api/evidence?path=src/app/link.rs&start=0&end=6",
            Some(&token),
        );
        assert!(matches!(symlink_reply.status, 404 | 409));
    }

    handle.shutdown();
}

#[test]
fn concurrent_connections_above_limit_return_503() {
    let repo = create_indexed_repo();
    let server = UiServer::bind(UiConfig::new(repo.path().to_path_buf(), 0)).expect("bind");
    let mut handle = server.start().expect("start");
    let addr = handle.local_addr();

    // Hold 8 slow-loris connections open without sending `\r\n\r\n`, occupying all 8 workers.
    let mut held: Vec<TcpStream> = Vec::new();
    for _ in 0..8 {
        let mut stream = TcpStream::connect(addr).expect("connect worker slot");
        stream
            .write_all(b"GET / HTTP/1.1\r\n")
            .expect("partial head");
        held.push(stream);
    }
    // Brief yield so the accept loop dispatches all 8 sockets to worker threads.
    std::thread::sleep(std::time::Duration::from_millis(80));

    let overflow = get_with_auth(addr, "/", None);
    assert_eq!(overflow.status, 503);
    assert_security_headers(&overflow);

    drop(held);
    handle.shutdown();
}
