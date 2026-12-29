use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, Thread},
    time::{Duration, Instant},
};

use anyhow::Result;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;

use crate::{
    App, db,
    embed::lock,
    extract::{self, Extracted, NEEDS_FFMPEG},
    media, model, scan, web,
    worker::Worker,
};

const PAUSE: Duration = Duration::from_secs(5);
const QUIET: Duration = Duration::from_secs(2);
const SCAN_GAP: Duration = Duration::from_secs(10);
const FULL_SCAN: Duration = Duration::from_secs(3600);
const RETRY: Duration = Duration::from_secs(600);
const FILE_TIMEOUT: Duration = Duration::from_secs(60);
const VIDEO_TIMEOUT: Duration = Duration::from_secs(600);
const BATCH: usize = 8;

#[derive(Default)]
pub struct State {
    pub paused: AtomicBool,
    pub ffmpeg: AtomicBool,
    pub current: Mutex<Option<String>>,
    pub error: Mutex<Option<String>>,
    scan_now: AtomicBool,
    changed: Mutex<Option<Instant>>,
    thread: OnceLock<Thread>,
}

impl State {
    pub fn new(paused: bool) -> Self {
        Self {
            paused: AtomicBool::new(paused),
            ..Self::default()
        }
    }

    pub fn wake(&self) {
        if let Some(thread) = self.thread.get() {
            thread.unpark();
        }
    }

    pub fn scan_now(&self) {
        self.scan_now.store(true, Ordering::SeqCst);
        self.wake();
    }
}

struct Indexer {
    app: App,
    connection: Connection,
    files: Worker,
    watcher: Option<RecommendedWatcher>,
    watched: Vec<PathBuf>,
    scanned: Instant,
    scan_took: Duration,
    failed_at: Option<Instant>,
}

pub fn run(app: App) -> Result<()> {
    let _ = app.index.thread.set(thread::current());
    app.index.scan_now.store(true, Ordering::SeqCst);
    let mut indexer = Indexer {
        connection: db::open(&app.data)?,
        files: Worker::new(&app.data),
        watcher: watcher(app.clone()),
        watched: Vec::new(),
        scanned: Instant::now(),
        scan_took: Duration::ZERO,
        failed_at: None,
        app,
    };
    loop {
        let busy = match indexer.step() {
            Ok(busy) => busy,
            Err(error) => {
                indexer.app.log(&format!("indexing: {error:#}"));
                false
            }
        };
        if !busy {
            *lock(&indexer.app.index.current) = None;
            indexer.files.stop();
            indexer.app.embedder.unload_if_idle();
            thread::park_timeout(PAUSE);
        }
    }
}

fn watcher(app: App) -> Option<RecommendedWatcher> {
    notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if event.is_ok_and(|event| !matches!(event.kind, EventKind::Access(_))) {
            *lock(&app.index.changed) = Some(Instant::now());
        }
    })
    .ok()
}

struct Waiting {
    id: i64,
    kind: String,
    title: String,
    text: String,
    preview: Option<Vec<u8>>,
    item: i64,
}

impl Indexer {
    fn step(&mut self) -> Result<bool> {
        if self.app.index.paused.load(Ordering::SeqCst) {
            return Ok(false);
        }
        if self.scan_is_due() {
            self.scan()?;
            return Ok(true);
        }
        Ok(self.read_next()? || self.embed_next()?)
    }

    fn scan_is_due(&self) -> bool {
        let state = &self.app.index;
        if state.scan_now.swap(false, Ordering::SeqCst) || self.scanned.elapsed() > FULL_SCAN {
            return true;
        }
        let mut changed = lock(&state.changed);
        let due = changed.is_some_and(|at| at.elapsed() > QUIET)
            && self.scanned.elapsed() > SCAN_GAP.max(self.scan_took * 20);
        if due {
            *changed = None;
        }
        due
    }

    fn scan(&mut self) -> Result<()> {
        *lock(&self.app.index.current) = Some("Looking for new files".into());
        let started = Instant::now();
        self.watch()?;
        scan::scan(&mut self.connection)?;
        if media::ffmpeg(&self.app.data).is_some() {
            self.app.index.ffmpeg.store(true, Ordering::SeqCst);
            self.connection.execute(
                "UPDATE items SET state = 'pending', error = NULL WHERE error = ?1",
                [NEEDS_FFMPEG],
            )?;
        }
        self.scan_took = started.elapsed();
        self.scanned = Instant::now();
        Ok(())
    }

    fn watch(&mut self) -> Result<()> {
        let wanted: Vec<PathBuf> = scan::folders(&self.connection)?
            .into_iter()
            .map(|folder| folder.1)
            .collect();
        let Some(watcher) = self.watcher.as_mut() else {
            return Ok(());
        };
        for gone in self.watched.iter().filter(|path| !wanted.contains(path)) {
            let _ = watcher.unwatch(gone);
        }
        self.watched
            .retain(|path| wanted.contains(path) && path.is_dir());
        for path in wanted {
            if !self.watched.contains(&path)
                && watcher.watch(&path, RecursiveMode::Recursive).is_ok()
            {
                self.watched.push(path);
            }
        }
        Ok(())
    }

    fn read_next(&mut self) -> Result<bool> {
        let next = self
            .connection
            .query_row(
                "SELECT id, kind, location, title FROM items WHERE state = 'pending'
                 ORDER BY CASE kind WHEN 'page' THEN 0 WHEN 'document' THEN 1 WHEN 'image' THEN 2 ELSE 3 END,
                          changed_at DESC LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let Some((id, kind, location, title)): Option<(i64, String, String, String)> = next else {
            return Ok(false);
        };
        *lock(&self.app.index.current) = Some(title.clone());
        let timeout = if kind == "video" {
            VIDEO_TIMEOUT
        } else {
            FILE_TIMEOUT
        };
        let request = json!({"op": "extract", "kind": kind, "location": location});
        let result = self
            .files
            .call(request, &[], timeout)
            .and_then(extract::unpack);
        match result {
            Ok(extracted) => self.store(id, &kind, &title, extracted)?,
            Err(error) => self.store_failure(id, &kind, &title, &format!("{error:#}"))?,
        }
        Ok(true)
    }

    fn store(&mut self, id: i64, kind: &str, title: &str, extracted: Extracted) -> Result<()> {
        let title = if extracted.title.is_empty() {
            title
        } else {
            &extracted.title
        };
        let change = self.connection.transaction()?;
        change.execute(
            "UPDATE items SET state = 'ready', error = ?2, title = ?3,
                site = CASE WHEN ?4 = '' THEN site ELSE ?4 END,
                author = CASE WHEN ?5 = '' THEN author ELSE ?5 END,
                description = CASE WHEN ?6 = '' THEN description ELSE ?6 END
             WHERE id = ?1",
            params![
                id,
                extracted.note,
                title,
                extracted.site,
                extracted.author,
                extracted.description
            ],
        )?;
        db::store_passages(&change, id, kind, title, extracted.passages)?;
        change.commit()?;
        Ok(())
    }

    fn store_failure(&mut self, id: i64, kind: &str, title: &str, error: &str) -> Result<()> {
        let change = self.connection.transaction()?;
        change.execute(
            "UPDATE items SET state = 'failed', error = ?2 WHERE id = ?1",
            params![id, error],
        )?;
        let has_passages: bool = change.query_row(
            "SELECT EXISTS (SELECT 1 FROM passages WHERE item_id = ?1)",
            [id],
            |row| row.get(0),
        )?;
        if kind != "page" || !has_passages {
            db::store_passages(&change, id, kind, title, Vec::new())?;
        }
        change.commit()?;
        Ok(())
    }

    fn embed_next(&mut self) -> Result<bool> {
        if self.failed_at.is_some_and(|at| at.elapsed() < RETRY) || !model::ready(&self.app.data) {
            return Ok(false);
        }
        let batch = self.waiting_passages()?;
        for waiting in &batch {
            if self.app.index.paused.load(Ordering::SeqCst) {
                return Ok(false);
            }
            *lock(&self.app.index.current) = Some(waiting.title.clone());
            match self.vector(waiting) {
                Ok(vector) => self.store_vector(waiting, Some(vector))?,
                Err(error) if self.app.embedder.document("", "test").is_ok() => {
                    self.app.log(&format!(
                        "skipped a part of item {}: {error:#}",
                        waiting.item
                    ));
                    self.store_vector(waiting, None)?;
                }
                Err(error) => {
                    self.failed_at = Some(Instant::now());
                    *lock(&self.app.index.error) =
                        Some(format!("The model could not run: {error:#}"));
                    return Ok(false);
                }
            }
        }
        if !batch.is_empty() {
            self.failed_at = None;
            *lock(&self.app.index.error) = None;
        }
        Ok(!batch.is_empty())
    }

    fn vector(&self, waiting: &Waiting) -> Result<Vec<u8>> {
        let embed = || match &waiting.preview {
            Some(preview) => self.app.embedder.image(preview),
            None => self.app.embedder.document(&waiting.title, &waiting.text),
        };
        embed().or_else(|_| embed())
    }

    fn waiting_passages(&self) -> Result<Vec<Waiting>> {
        let mut query = self.connection.prepare_cached(
            "SELECT p.id, i.id, i.kind, i.title, p.text, v.jpeg
             FROM passages p JOIN items i ON i.id = p.item_id LEFT JOIN previews v ON v.passage_id = p.id
             WHERE p.embed = 1
             ORDER BY CASE i.kind WHEN 'page' THEN 0 WHEN 'document' THEN 1 WHEN 'image' THEN 2 ELSE 3 END,
                      i.changed_at DESC, p.seq LIMIT ?1",
        )?;
        let rows = query.query_map([BATCH], |row| {
            Ok(Waiting {
                id: row.get(0)?,
                item: row.get(1)?,
                kind: row.get(2)?,
                title: row.get(3)?,
                text: row.get(4)?,
                preview: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn store_vector(&mut self, waiting: &Waiting, vector: Option<Vec<u8>>) -> Result<()> {
        let change = self.connection.transaction()?;
        let still_there =
            change.execute("UPDATE passages SET embed = 0 WHERE id = ?1", [waiting.id])? == 1;
        if let Some(vector) = vector.filter(|_| still_there) {
            change.execute(
                "INSERT OR REPLACE INTO vectors (passage_id, item_id, kind, data) VALUES (?1, ?2, ?3, ?4)",
                params![waiting.id, waiting.item, waiting.kind, vector],
            )?;
        }
        change.commit()?;
        Ok(())
    }
}

pub struct Page<'a> {
    pub url: &'a str,
    pub title: &'a str,
    pub site: &'a str,
    pub author: &'a str,
    pub description: &'a str,
    pub text: &'a str,
}

pub fn save_page(connection: &mut Connection, page: &Page) -> Result<i64> {
    let fetch = page.text.trim().is_empty() || web::needs_fetch(page.url);
    let title = if page.title.is_empty() {
        page.url
    } else {
        page.title
    };
    let change = connection.transaction()?;
    let known: Option<i64> = change
        .query_row(
            "SELECT id FROM items WHERE location = ?1",
            [page.url],
            |row| row.get(0),
        )
        .optional()?;
    let id: i64 = change.query_row(
        "INSERT INTO items (kind, location, title, site, author, description, changed_at, state)
         VALUES ('page', ?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (location) DO UPDATE SET
            title = CASE WHEN ?2 = ?1 THEN title ELSE ?2 END,
            site = CASE WHEN ?3 = '' THEN site ELSE ?3 END,
            author = CASE WHEN ?4 = '' THEN author ELSE ?4 END,
            description = CASE WHEN ?5 = '' THEN description ELSE ?5 END,
            changed_at = ?6, visits = visits + 1,
            state = CASE WHEN state = 'ready' THEN state ELSE ?7 END
         RETURNING id",
        params![
            page.url,
            title,
            page.site,
            page.author,
            page.description,
            db::now(),
            if fetch { "pending" } else { "ready" }
        ],
        |row| row.get(0),
    )?;
    let passages = extract::passages(page.text);
    if known.is_none() || (!fetch && !same_text(&change, id, &passages)?) {
        db::store_passages(&change, id, "page", title, passages)?;
    }
    change.commit()?;
    Ok(id)
}

fn same_text(connection: &Connection, item: i64, passages: &[extract::Passage]) -> Result<bool> {
    let mut query =
        connection.prepare("SELECT text FROM passages WHERE item_id = ?1 ORDER BY seq")?;
    let known: Vec<String> = query
        .query_map([item], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(known
        .iter()
        .eq(passages.iter().map(|passage| &passage.text)))
}

pub fn inside_a_folder(connection: &Connection, path: &Path) -> Result<bool> {
    let real = scan::real_path(path)?;
    Ok(scan::folders(connection)?
        .iter()
        .any(|(_, folder)| real.starts_with(folder)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::temporary;

    #[test]
    fn saving_a_page_twice_only_counts_the_visit() {
        let data = temporary("pages");
        db::prepare(&data).unwrap();
        let mut connection = db::open(&data).unwrap();
        let mut page = Page {
            url: "https://example.com/bread",
            title: "Bread",
            site: "",
            author: "",
            description: "",
            text: "Mix flour and water.",
        };
        let id = save_page(&mut connection, &page).unwrap();
        connection
            .execute("UPDATE passages SET embed = 0", [])
            .unwrap();
        assert_eq!(save_page(&mut connection, &page).unwrap(), id);
        let waiting = |connection: &Connection| -> (i64, i64) {
            connection
                .query_row(
                    "SELECT visits, (SELECT sum(embed) FROM passages) FROM items",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap()
        };
        assert_eq!(waiting(&connection), (2, 0));
        page.text = "Mix flour, water and salt.";
        save_page(&mut connection, &page).unwrap();
        assert_eq!(waiting(&connection), (3, 1));
    }
}
