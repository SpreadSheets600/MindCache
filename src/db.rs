use std::{
    path::Path,
    time::{Duration, SystemTime},
};

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Serialize, de::DeserializeOwned};

use crate::{extract::Passage, graph, model};

const EMBEDDED_PASSAGES: usize = 200;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS folders (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE
);
CREATE TABLE IF NOT EXISTS items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL,
    location TEXT NOT NULL UNIQUE,
    folder_id INTEGER REFERENCES folders(id) ON DELETE CASCADE,
    title TEXT NOT NULL DEFAULT '',
    site TEXT NOT NULL DEFAULT '',
    author TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    size INTEGER NOT NULL DEFAULT 0,
    changed_at INTEGER NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending',
    error TEXT,
    visits INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX IF NOT EXISTS items_state ON items(state);
CREATE INDEX IF NOT EXISTS items_folder ON items(folder_id);
CREATE INDEX IF NOT EXISTS items_recent ON items(changed_at);
CREATE TABLE IF NOT EXISTS passages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    item_id INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    text TEXT NOT NULL,
    seconds REAL,
    embed INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS passages_item ON passages(item_id, seq);
CREATE INDEX IF NOT EXISTS passages_waiting ON passages(id) WHERE embed = 1;
CREATE TABLE IF NOT EXISTS vectors (
    passage_id INTEGER PRIMARY KEY REFERENCES passages(id) ON DELETE CASCADE,
    item_id INTEGER NOT NULL,
    kind TEXT NOT NULL,
    data BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS previews (
    passage_id INTEGER PRIMARY KEY REFERENCES passages(id) ON DELETE CASCADE,
    jpeg BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS topics (
    item_id INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    term TEXT NOT NULL,
    weight REAL NOT NULL,
    PRIMARY KEY (item_id, term)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;
CREATE VIRTUAL TABLE IF NOT EXISTS words USING fts5(
    title, text, content = '', contentless_delete = 1, tokenize = 'porter unicode61'
);
CREATE TRIGGER IF NOT EXISTS passages_removed AFTER DELETE ON passages BEGIN
    DELETE FROM words WHERE rowid = old.id;
END;
";

pub fn open(data: &Path) -> Result<Connection> {
    let connection = Connection::open(data.join("mindcache.db"))?;
    connection.busy_timeout(Duration::from_secs(10))?;
    connection.pragma_update(None, "foreign_keys", true)?;
    connection.pragma_update(None, "synchronous", "NORMAL")?;
    Ok(connection)
}

pub fn prepare(data: &Path) -> Result<()> {
    let mut connection = open(data)?;
    connection.pragma_update(None, "journal_mode", "WAL")?;
    connection.execute_batch(SCHEMA)?;
    let built_with: Option<String> = setting(&connection, "model")?;
    if built_with.as_deref() != Some(model::VERSION) {
        let change = connection.transaction()?;
        change.execute("DELETE FROM vectors", [])?;
        change.execute(
            "UPDATE passages SET embed = 1 WHERE seq <= ?1
             AND (text <> '' OR EXISTS (SELECT 1 FROM previews WHERE passage_id = passages.id))",
            [EMBEDDED_PASSAGES],
        )?;
        set_setting(&change, "model", &model::VERSION)?;
        change.commit()?;
    }
    Ok(())
}

pub fn setting<T: DeserializeOwned>(connection: &Connection, key: &str) -> Result<Option<T>> {
    let value: Option<String> = connection
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(value.and_then(|value| serde_json::from_str(&value).ok()))
}

pub fn set_setting<T: Serialize>(connection: &Connection, key: &str, value: &T) -> Result<()> {
    connection.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, serde_json::to_string(value)?],
    )?;
    Ok(())
}

pub fn now() -> i64 {
    milliseconds(SystemTime::now())
}

pub fn milliseconds(time: SystemTime) -> i64 {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

pub fn store_passages(
    change: &Transaction,
    item: i64,
    kind: &str,
    title: &str,
    mut passages: Vec<Passage>,
) -> Result<()> {
    if kind == "video" || passages.is_empty() {
        passages.insert(0, Passage::default());
    }
    change.execute("DELETE FROM passages WHERE item_id = ?1", [item])?;
    let mut add = change.prepare_cached(
        "INSERT INTO passages (item_id, seq, text, seconds, embed) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    let mut add_preview =
        change.prepare_cached("INSERT INTO previews (passage_id, jpeg) VALUES (?1, ?2)")?;
    for (seq, passage) in passages.iter().enumerate() {
        let has_content = !passage.text.trim().is_empty() || !passage.preview.is_empty();
        add.execute(params![
            item,
            seq,
            passage.text,
            passage.seconds,
            has_content && seq <= EMBEDDED_PASSAGES
        ])?;
        if !passage.preview.is_empty() {
            add_preview.execute(params![change.last_insert_rowid(), passage.preview])?;
        }
    }
    store_words(change, item, kind, title)?;
    change.execute("DELETE FROM topics WHERE item_id = ?1", [item])?;
    let mut add_topic =
        change.prepare_cached("INSERT INTO topics (item_id, term, weight) VALUES (?1, ?2, ?3)")?;
    for (term, weight) in graph::topics(title, passages.iter().map(|passage| passage.text.as_str()))
    {
        add_topic.execute(params![item, term, weight])?;
    }
    Ok(())
}

pub fn store_words(change: &Transaction, item: i64, kind: &str, title: &str) -> Result<()> {
    change.execute(
        "DELETE FROM words WHERE rowid IN (SELECT id FROM passages WHERE item_id = ?1)",
        [item],
    )?;
    let title = if kind == "page" {
        title.to_owned()
    } else {
        let location: String =
            change.query_row("SELECT location FROM items WHERE id = ?1", [item], |row| {
                row.get(0)
            })?;
        let parent = Path::new(&location).parent().and_then(Path::file_name);
        let folder = parent
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        format!("{folder} {title}").replace('_', " ")
    };
    change.execute(
        "INSERT INTO words (rowid, title, text)
         SELECT id, ?2, text FROM passages WHERE item_id = ?1 AND (seq = 0 OR text <> '')",
        params![item, title],
    )?;
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use std::path::PathBuf;

    use super::*;

    pub fn temporary(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("mindcache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    pub fn add_item(connection: &Connection, kind: &str, location: &str, title: &str) -> i64 {
        connection
            .execute(
                "INSERT INTO items (kind, location, title, changed_at, state) VALUES (?1, ?2, ?3, ?4, 'ready')",
                params![kind, location, title, now()],
            )
            .unwrap();
        connection.last_insert_rowid()
    }

    fn count(connection: &Connection, sql: &str) -> i64 {
        connection.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    #[test]
    fn removing_an_item_removes_everything_about_it() {
        let data = temporary("db");
        prepare(&data).unwrap();
        let mut connection = open(&data).unwrap();
        let item = add_item(
            &connection,
            "document",
            "/Trips/japan_plan.txt",
            "japan_plan.txt",
        );
        let change = connection.transaction().unwrap();
        let text = vec![
            Passage::text("tickets for the train".into()),
            Passage::text("hotel".into()),
        ];
        store_passages(&change, item, "document", "japan_plan.txt", text).unwrap();
        change.commit().unwrap();
        let found = "SELECT count(*) FROM words WHERE words MATCH 'trips OR ticket'";
        assert_eq!(count(&connection, found), 2);
        assert_eq!(
            count(&connection, "SELECT count(*) FROM passages WHERE embed = 1"),
            2
        );

        connection.execute("DELETE FROM items", []).unwrap();
        assert_eq!(count(&connection, found), 0);
        assert_eq!(count(&connection, "SELECT count(*) FROM passages"), 0);
        assert_eq!(count(&connection, "SELECT count(*) FROM topics"), 0);
    }

    #[test]
    fn a_new_model_rebuilds_vectors() {
        let data = temporary("model-change");
        prepare(&data).unwrap();
        let mut connection = open(&data).unwrap();
        let item = add_item(&connection, "page", "https://example.com", "Example");
        let change = connection.transaction().unwrap();
        store_passages(
            &change,
            item,
            "page",
            "Example",
            vec![Passage::text("words".into())],
        )
        .unwrap();
        change.commit().unwrap();
        connection.execute_batch("UPDATE passages SET embed = 0; INSERT INTO vectors SELECT id, item_id, 'page', x'00' FROM passages;").unwrap();
        prepare(&data).unwrap();
        assert_eq!(count(&connection, "SELECT count(*) FROM vectors"), 1);
        set_setting(&connection, "model", &"older").unwrap();
        prepare(&data).unwrap();
        assert_eq!(count(&connection, "SELECT count(*) FROM vectors"), 0);
        assert_eq!(
            count(&connection, "SELECT count(*) FROM passages WHERE embed = 1"),
            1
        );
    }
}
