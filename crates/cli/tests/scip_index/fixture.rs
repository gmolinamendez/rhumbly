use assert_cmd::Command;
use serde_json::Value;
use std::{fs, path::Path};

fn bytes_field(tag: u8, value: &[u8], out: &mut Vec<u8>) {
    out.push((tag << 3) | 2);
    write_varint(value.len() as u64, out);
    out.extend_from_slice(value);
}

fn int_field(tag: u8, value: u64, out: &mut Vec<u8>) {
    out.push(tag << 3);
    write_varint(value, out);
}

fn write_varint(mut value: u64, out: &mut Vec<u8>) {
    while value >= 128 {
        out.push(u8::try_from(value & 127).expect("7 bits") | 128);
        value >>= 7;
    }
    out.push(u8::try_from(value).expect("7 bits"));
}

pub(super) fn occ(range: &[u32], enclosing: Option<&[u32]>, symbol: &str, roles: u64) -> Vec<u8> {
    let mut out = Vec::new();
    for &v in range {
        int_field(1, u64::from(v), &mut out);
    }
    bytes_field(2, symbol.as_bytes(), &mut out);
    if roles != 0 {
        int_field(3, roles, &mut out);
    }
    if let Some(enc) = enclosing {
        for &v in enc {
            int_field(7, u64::from(v), &mut out);
        }
    }
    out
}

pub(super) fn scip_doc(path: &str, occs: &[Vec<u8>]) -> Vec<u8> {
    let mut doc = Vec::new();
    bytes_field(1, path.as_bytes(), &mut doc);
    for o in occs {
        bytes_field(2, o, &mut doc);
    }
    bytes_field(4, b"rust", &mut doc);
    int_field(6, 1, &mut doc);
    doc
}

pub(super) fn scip_payload(docs: &[Vec<u8>]) -> Vec<u8> {
    let mut tool = Vec::new();
    bytes_field(1, b"rust-analyzer", &mut tool);
    bytes_field(2, b"1.100", &mut tool);
    let mut meta = Vec::new();
    bytes_field(2, &tool, &mut meta);
    int_field(4, 1, &mut meta);

    let mut out = Vec::new();
    bytes_field(1, &meta, &mut out);
    for doc in docs {
        bytes_field(2, doc, &mut out);
    }
    out
}

pub(super) fn rhumbly(repo: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    cmd.args(args).arg("--repo").arg(repo);
    cmd
}

pub(super) fn json(repo: &Path, args: &[&str]) -> Value {
    let out = rhumbly(repo, args).assert().success();
    serde_json::from_slice(&out.get_output().stdout).expect("valid json")
}

pub(super) fn git(repo: &Path, args: &[&str]) -> bool {
    let output = std::process::Command::new("git")
        .current_dir(repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", repo.join("absent-git-config"))
        .env("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z")
        .args([
            "-c",
            "user.name=Rhumbly Tests",
            "-c",
            "user.email=rhumbly@example.invalid",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .output();
    match output {
        Ok(out) => {
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            true
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(err) => {
            assert_eq!(
                err.kind(),
                std::io::ErrorKind::NotFound,
                "git failed: {err}"
            );
            false
        }
    }
}

pub(super) fn write_rust_call_fixture(repo: &Path) -> Vec<u8> {
    fs::write(
        repo.join("lib.rs"),
        "fn target() {}\nfn caller() { target(); }\n",
    )
    .expect("write source");
    let target = "rust-analyzer cargo pkg 1.0 target().";
    let caller = "rust-analyzer cargo pkg 1.0 caller().";
    let document = scip_doc(
        "lib.rs",
        &[
            occ(&[0, 3, 9], Some(&[0, 0, 14]), target, 1),
            occ(&[1, 3, 9], Some(&[1, 0, 25]), caller, 1),
            occ(&[1, 14, 20], None, target, 0),
        ],
    );
    scip_payload(&[document])
}
