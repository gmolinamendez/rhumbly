use std::path::Path;

use rusqlite::{Connection, OpenFlags};

use super::{Link, assert_links, indexed};

const SOURCE: &[u8] = br"
class Worker { public void Ping() {} }
class Other { public void Ping() {} public void Pong() {} }
class Entry {
    void Run(Worker worker) { worker.Ping(); }
    void Missing(Worker worker) { worker.Pong(); }
}
";

#[test]
fn a_malformed_stored_path_uses_the_direct_receiver_type_to_narrow() {
    let workspace = indexed(&[("sample.cs", SOURCE)]);
    let _connection = corrupt_receiver_path(workspace.path(), "Ping");

    assert_links(
        workspace.path(),
        "Entry.Run",
        "Ping",
        2,
        &[Link::receiver_type("Worker.Ping")],
    );
}

#[test]
fn a_malformed_stored_path_keeps_name_candidates_without_a_definer() {
    let workspace = indexed(&[("sample.cs", SOURCE)]);
    assert_links(workspace.path(), "Entry.Missing", "Pong", 1, &[]);

    let _connection = corrupt_receiver_path(workspace.path(), "Pong");
    assert_links(
        workspace.path(),
        "Entry.Missing",
        "Pong",
        1,
        &[Link::candidate("Other.Pong")],
    );
}

fn corrupt_receiver_path(root: &Path, called_name: &str) -> Connection {
    let database = rhumbly_index::init(root)
        .expect("locate index database")
        .index_db;
    let connection = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .expect("open index database");
    // Write past extraction sanitization so the resolver sees a malformed stored path.
    let changed = connection
        .execute(
            "UPDATE reference SET receiver_path = ?1 WHERE name = ?2 AND receiver_type = ?3",
            ["Worker..Next", called_name, "Worker`0"],
        )
        .expect("inject malformed receiver path");
    assert_eq!(changed, 1);
    // Keep the connection open so SQLite leaves the WAL sidecars available to readers.
    connection
}
