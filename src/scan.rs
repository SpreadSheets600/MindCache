use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, Transaction, params};

use crate::db;

const EXCLUDED_FOLDERS: [&str; 12] = [
    "$recycle.bin",
    "__pycache__",
    "appdata",
    "build",
    "dist",
    "node_modules",
    "site-packages",
    "system volume information",
    "target",
    "venv",
    "windows.old",
    "windowsapps",
];
const SYSTEM_FOLDERS: [&str; 11] = [
    "dev",
    "perflogs",
    "proc",
    "program files",
    "program files (x86)",
    "programdata",
    "recovery",
    "run",
    "snap",
    "sys",
    "windows",
];
const EXCLUDED_PREFIXES: [&str; 4] = [".", "~$", "id_rsa", "id_ed25519"];
const EXCLUDED_SUFFIXES: [&str; 3] = [".min.js", "package-lock.json", "pnpm-lock.yaml"];
const IMAGES: [&str; 8] = ["jpg", "jpeg", "png", "webp", "gif", "bmp", "tif", "tiff"];
const VIDEOS: [&str; 11] = [
    "mp4", "mkv", "webm", "mov", "avi", "m4v", "wmv", "flv", "mpg", "mpeg", "3gp",
];
const DOCUMENTS: [&str; 45] = [
    "pdf", "docx", "pptx", "xlsx", "txt", "md", "markdown", "rst", "org", "csv", "tsv", "json",
    "yaml", "yml", "toml", "ini", "cfg", "log", "xml", "html", "htm", "css", "py", "js", "ts",
    "tsx", "jsx", "dart", "java", "kt", "c", "h", "cpp", "hpp", "cs", "go", "rs", "rb", "php",
    "swift", "sh", "sql", "tex", "bib", "conf",
];

struct Found {
    kind: &'static str,
    size: i64,
    changed_at: i64,
}

struct Known {
    id: i64,
    size: i64,
    changed_at: i64,
}

#[derive(Default)]
struct Walk {
    files: HashMap<String, Found>,
    unreadable: Vec<PathBuf>,
}

pub fn kind(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_lowercase();
    let extension = extension.as_str();
    if IMAGES.contains(&extension) {
        Some("image")
    } else if VIDEOS.contains(&extension) {
        Some("video")
    } else if DOCUMENTS.contains(&extension) {
        Some("document")
    } else {
        None
    }
}

pub fn folders(connection: &Connection) -> Result<Vec<(i64, PathBuf)>> {
    let mut query = connection.prepare("SELECT id, path FROM folders ORDER BY path")?;
    let rows = query.query_map([], |row| {
        Ok((row.get(0)?, PathBuf::from(row.get::<_, String>(1)?)))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn real_path(path: &Path) -> Result<PathBuf> {
    let real = fs::canonicalize(path)?;
    let text = real.to_str().context("this name cannot be read")?;
    let plain = match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(text).to_owned(),
    };
    Ok(plain.into())
}

pub fn add_folder(connection: &mut Connection, path: &Path) -> Result<()> {
    ensure!(path.is_absolute(), "choose a full folder path");
    let path = real_path(path).context("this folder does not exist")?;
    ensure!(path.is_dir(), "this is not a folder");
    let existing = folders(connection)?;
    if let Some((_, parent)) = existing.iter().find(|(_, known)| path.starts_with(known)) {
        anyhow::bail!("this folder is already covered by {}", parent.display());
    }
    let change = connection.transaction()?;
    change.execute("INSERT INTO folders (path) VALUES (?1)", [path.to_str()])?;
    let id = change.last_insert_rowid();
    for (child, _) in existing
        .iter()
        .filter(|(_, known)| known.starts_with(&path))
    {
        change.execute(
            "UPDATE items SET folder_id = ?1 WHERE folder_id = ?2",
            [id, *child],
        )?;
        change.execute("DELETE FROM folders WHERE id = ?1", [child])?;
    }
    change.commit()?;
    Ok(())
}

pub fn scan(connection: &mut Connection) -> Result<()> {
    for (id, root) in folders(connection)? {
        if fs::read_dir(&root).is_ok() {
            let walk = walk(&root);
            let change = connection.transaction()?;
            store(&change, id, walk)?;
            change.commit()?;
        }
    }
    Ok(())
}

fn walk(root: &Path) -> Walk {
    let mut walk = Walk::default();
    let mut waiting = vec![root.to_path_buf()];
    while let Some(folder) = waiting.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            walk.unreadable.push(folder);
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let (Ok(file_type), Some(location)) = (entry.file_type(), path.to_str()) else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if file_type.is_symlink()
                || EXCLUDED_PREFIXES
                    .iter()
                    .any(|prefix| name.starts_with(prefix))
            {
                continue;
            }
            if file_type.is_dir() {
                let system = folder.parent().is_none() && SYSTEM_FOLDERS.contains(&name.as_str());
                if !system && !EXCLUDED_FOLDERS.contains(&name.as_str()) {
                    waiting.push(path);
                }
                continue;
            }
            if EXCLUDED_SUFFIXES
                .iter()
                .any(|suffix| name.ends_with(suffix))
            {
                continue;
            }
            let (Some(kind), Ok(details)) = (kind(&path), entry.metadata()) else {
                continue;
            };
            if !details.is_file() || details.len() == 0 || only_in_cloud(&details) {
                continue;
            }
            let found = Found {
                kind,
                size: details.len() as i64,
                changed_at: details.modified().map_or(0, db::milliseconds),
            };
            walk.files.insert(location.to_owned(), found);
        }
    }
    walk
}

#[cfg(windows)]
fn only_in_cloud(details: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    details.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

#[cfg(not(windows))]
fn only_in_cloud(_: &fs::Metadata) -> bool {
    false
}

fn store(change: &Transaction, folder: i64, walk: Walk) -> Result<()> {
    let mut known = known_items(change, folder)?;
    let mut added = Vec::new();
    for (location, found) in walk.files {
        match known.remove(&location) {
            Some(old) if (old.size, old.changed_at) == (found.size, found.changed_at) => {}
            Some(old) => {
                change.execute(
                    "UPDATE items SET state = 'pending', size = ?2, changed_at = ?3 WHERE id = ?1",
                    params![old.id, found.size, found.changed_at],
                )?;
            }
            None => added.push((location, found)),
        }
    }
    known.retain(|location, _| {
        !walk
            .unreadable
            .iter()
            .any(|folder| Path::new(location).starts_with(folder))
    });

    let mut moved: HashMap<(i64, i64, String), i64> = known
        .iter()
        .map(|(location, old)| ((old.size, old.changed_at, extension(location)), old.id))
        .collect();
    let mut kept = HashSet::new();
    for (location, found) in added {
        let title = file_name(&location);
        if let Some(id) = moved.remove(&(found.size, found.changed_at, extension(&location))) {
            change.execute(
                "UPDATE items SET location = ?2, title = ?3 WHERE id = ?1",
                params![id, location, title],
            )?;
            db::store_words(change, id, found.kind, &title)?;
            kept.insert(id);
            continue;
        }
        change.execute(
            "INSERT INTO items (kind, location, folder_id, title, size, changed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (location) DO UPDATE SET folder_id = excluded.folder_id",
            params![found.kind, location, folder, title, found.size, found.changed_at],
        )?;
    }
    for old in known.values().filter(|old| !kept.contains(&old.id)) {
        change.execute("DELETE FROM items WHERE id = ?1", [old.id])?;
    }
    Ok(())
}

fn known_items(change: &Transaction, folder: i64) -> Result<HashMap<String, Known>> {
    let mut query =
        change.prepare("SELECT location, id, size, changed_at FROM items WHERE folder_id = ?1")?;
    let rows = query.query_map([folder], |row| {
        let known = Known {
            id: row.get(1)?,
            size: row.get(2)?,
            changed_at: row.get(3)?,
        };
        Ok((row.get(0)?, known))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn file_name(location: &str) -> String {
    let name = Path::new(location).file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

fn extension(location: &str) -> String {
    let extension = Path::new(location).extension().unwrap_or_default();
    extension.to_string_lossy().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::temporary;

    fn locations(connection: &Connection) -> Vec<(i64, String)> {
        let mut query = connection
            .prepare("SELECT id, title FROM items ORDER BY title")
            .unwrap();
        let rows = query
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    }

    #[test]
    fn scan_follows_what_happens_in_a_folder() {
        let data = temporary("scan");
        db::prepare(&data).unwrap();
        let mut connection = db::open(&data).unwrap();
        let root = data.join("Files");
        for folder in ["sub", ".git", "node_modules"] {
            fs::create_dir_all(root.join(folder)).unwrap();
            fs::write(root.join(folder).join("inside.txt"), folder).unwrap();
        }
        fs::write(root.join("photo.JPG"), "not really a photo").unwrap();
        fs::write(root.join(".env"), "SECRET=1").unwrap();
        fs::write(root.join("program.exe"), "x").unwrap();
        fs::write(root.join("empty.txt"), "").unwrap();
        add_folder(&mut connection, &root).unwrap();
        assert!(add_folder(&mut connection, &root.join("sub")).is_err());
        scan(&mut connection).unwrap();
        let first = locations(&connection);
        assert_eq!(
            first.iter().map(|item| item.1.as_str()).collect::<Vec<_>>(),
            ["inside.txt", "photo.JPG"]
        );

        fs::rename(root.join("photo.JPG"), root.join("sub/holiday.jpg")).unwrap();
        fs::remove_file(root.join("sub/inside.txt")).unwrap();
        connection
            .execute("UPDATE items SET state = 'ready'", [])
            .unwrap();
        scan(&mut connection).unwrap();
        assert_eq!(
            locations(&connection),
            [(first[1].0, "holiday.jpg".to_owned())]
        );

        fs::write(root.join("sub/holiday.jpg"), "a different and longer photo").unwrap();
        scan(&mut connection).unwrap();
        let state: String = connection
            .query_row("SELECT state FROM items", [], |row| row.get(0))
            .unwrap();
        assert_eq!(state, "pending");

        fs::rename(&root, data.join("Away")).unwrap();
        scan(&mut connection).unwrap();
        assert_eq!(locations(&connection).len(), 1);
        fs::rename(data.join("Away"), &root).unwrap();

        add_folder(&mut connection, &data).unwrap();
        assert_eq!(folders(&connection).unwrap().len(), 1);
        assert_eq!(locations(&connection).len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn links_out_of_a_folder_are_not_followed() {
        let data = temporary("links");
        fs::create_dir_all(data.join("inside")).unwrap();
        fs::create_dir_all(data.join("outside")).unwrap();
        fs::write(data.join("outside/private.txt"), "private").unwrap();
        std::os::unix::fs::symlink(data.join("outside"), data.join("inside/link")).unwrap();
        std::os::unix::fs::symlink(
            data.join("outside/private.txt"),
            data.join("inside/file.txt"),
        )
        .unwrap();
        assert!(walk(&data.join("inside")).files.is_empty());
    }
}
