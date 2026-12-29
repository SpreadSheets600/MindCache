use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    thread,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path as UrlPath, Query, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{Next, from_fn_with_state},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tower::ServiceExt;
use tower_http::services::ServeFile;
use url::Url;

use crate::{App, db, desktop, embed::lock, graph, index, model, scan, search, web};

const EXTENSION: &str = "chrome-extension://madgiofmobpiddlpojcefbnogkeiklbh";
const LARGEST_BODY: usize = 10 * 1024 * 1024;
const LONGEST_ADDRESS: usize = 4096;
const LONGEST_QUERY: usize = 500;
const PAGE_SIZE: usize = 60;
const SHOWN_PASSAGES: usize = 400;
const POLICY: &str = "default-src 'self'; img-src 'self' blob: data:; style-src 'self' 'unsafe-inline'; \
                      frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

struct Failure(anyhow::Error);

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        Self(error)
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": format!("{:#}", self.0)})),
        )
            .into_response()
    }
}

type Answer<T> = Result<T, Failure>;

async fn work<T: Send + 'static>(
    app: &App,
    task: impl FnOnce(&App, &mut Connection) -> Result<T> + Send + 'static,
) -> Answer<T> {
    let app = app.clone();
    let result = tokio::task::spawn_blocking(move || {
        let mut connection = db::open(&app.data)?;
        task(&app, &mut connection)
    });
    Ok(result.await.context("the request stopped")??)
}

pub async fn serve(app: App, listener: TcpListener) -> Result<()> {
    axum::serve(listener, router(app)).await?;
    Ok(())
}

fn router(app: App) -> Router {
    Router::new()
        .route(
            "/",
            get(|| asset("text/html; charset=utf-8", include_str!("../ui/index.html"))),
        )
        .route(
            "/style.css",
            get(|| asset("text/css", include_str!("../ui/style.css"))),
        )
        .route(
            "/app.js",
            get(|| asset("text/javascript", include_str!("../ui/app.js"))),
        )
        .route(
            "/graph.js",
            get(|| asset("text/javascript", include_str!("../ui/graph.js"))),
        )
        .route(
            "/icon.svg",
            get(|| asset("image/svg+xml", include_str!("../ui/icon.svg"))),
        )
        .route("/api/status", get(status))
        .route("/api/search", get(find))
        .route("/api/items", get(items))
        .route("/api/items/{id}", get(item).delete(remove_item))
        .route("/api/items/{id}/file", get(file))
        .route("/api/items/{id}/open", post(open))
        .route("/api/previews/{id}", get(preview))
        .route("/api/folders", get(folders).post(add_folder))
        .route("/api/folders/{id}", axum::routing::delete(remove_folder))
        .route("/api/browse", get(browse))
        .route("/api/pages", post(save_page))
        .route("/api/settings", get(settings).put(change_settings))
        .route("/api/model/download", post(download))
        .route("/api/rescan", post(rescan))
        .route("/api/graph", get(show_graph))
        .route("/api/quit", post(quit))
        .layer(DefaultBodyLimit::max(LARGEST_BODY))
        .layer(from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

async fn asset(kind: &'static str, content: &'static str) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        content,
    )
}

async fn guard(State(app): State<App>, request: Request, next: Next) -> Response {
    if !allowed(
        request.headers(),
        request.method(),
        request.uri().path(),
        app.port,
    ) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if request
        .headers()
        .get(header::ORIGIN)
        .is_some_and(|origin| origin == EXTENSION)
    {
        app.extension_seen.store(true, Ordering::Relaxed);
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(POLICY),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

fn allowed(headers: &HeaderMap, method: &Method, path: &str, port: u16) -> bool {
    let value = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let own = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !value("host").is_some_and(|host| own.iter().any(|known| known == host)) {
        return false;
    }
    if let Some(origin) = value("origin") {
        let origin_host = origin.strip_prefix("http://");
        return origin == EXTENSION
            || origin_host.is_some_and(|host| own.iter().any(|known| known == host));
    }
    let from_a_website = matches!(value("sec-fetch-site"), Some("cross-site" | "same-site"));
    !from_a_website || value("x-mindcache").is_some() || (path == "/" && method == Method::GET)
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub paused: bool,
    automatic: bool,
    delay_seconds: u32,
    excluded: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            paused: false,
            automatic: false,
            delay_seconds: 10,
            excluded: [
                "localhost",
                "127.0.0.1",
                "google.com/search",
                "youtube.com/results",
            ]
            .map(str::to_owned)
            .into(),
        }
    }
}

impl Settings {
    pub fn load(connection: &Connection) -> Result<Self> {
        Ok(db::setting(connection, "settings")?.unwrap_or_default())
    }

    fn excludes(&self, url: &Url) -> bool {
        let host = url.host_str().unwrap_or_default();
        self.excluded.iter().any(|rule| {
            let (domain, path) = rule.split_once('/').unwrap_or((rule, ""));
            let same_site = host == domain
                || host
                    .strip_suffix(domain)
                    .is_some_and(|rest| rest.ends_with('.'));
            same_site && url.path()[1..].starts_with(path)
        })
    }
}

async fn settings(State(app): State<App>) -> Answer<Json<Value>> {
    work(&app, |_, connection| {
        let mut settings = serde_json::to_value(Settings::load(connection)?)?;
        settings["startAtSignIn"] = desktop::starts_at_sign_in().into();
        Ok(Json(settings))
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Change {
    start_at_sign_in: bool,
    #[serde(flatten)]
    settings: Settings,
}

async fn change_settings(
    State(app): State<App>,
    Json(mut change): Json<Change>,
) -> Answer<StatusCode> {
    work(&app, move |app, connection| {
        let settings = &mut change.settings;
        settings.delay_seconds = settings.delay_seconds.min(600);
        for rule in &mut settings.excluded {
            let plain = rule.trim().to_lowercase();
            let plain = plain
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .trim_start_matches("www.");
            *rule = plain.trim_end_matches('/').to_owned();
        }
        settings.excluded.retain(|rule| !rule.is_empty());
        db::set_setting(connection, "settings", settings)?;
        app.index.paused.store(settings.paused, Ordering::SeqCst);
        app.index.wake();
        desktop::start_at_sign_in(change.start_at_sign_in)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

async fn status(State(app): State<App>) -> Answer<Json<Value>> {
    work(&app, |app, connection| {
        let mut counts = json!({"page": 0, "document": 0, "image": 0, "video": 0});
        let mut query = connection.prepare("SELECT kind, count(*) FROM items GROUP BY kind")?;
        for row in query.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })? {
            let (kind, count) = row?;
            counts[kind] = count.into();
        }
        let count = |sql: &str| connection.query_row(sql, [], |row| row.get::<_, i64>(0));
        Ok(Json(json!({
            "version": env!("CARGO_PKG_VERSION"),
            "counts": counts,
            "folders": count("SELECT count(*) FROM folders")?,
            "unread": count("SELECT count(*) FROM items WHERE state = 'pending'")?,
            "failed": count("SELECT count(*) FROM items WHERE state = 'failed'")?,
            "waiting": count("SELECT count(DISTINCT item_id) FROM passages WHERE embed = 1")?,
            "current": *lock(&app.index.current),
            "error": *lock(&app.index.error),
            "paused": app.index.paused.load(Ordering::SeqCst),
            "ffmpeg": app.index.ffmpeg.load(Ordering::SeqCst),
            "extension": app.extension_seen.load(Ordering::Relaxed),
            "model": {
                "ready": model::ready(&app.data),
                "loaded": app.embedder.loaded(),
                "downloading": app.download.active.load(Ordering::SeqCst),
                "received": app.download.received.load(Ordering::SeqCst),
                "size": model::total_size(),
                "error": *lock(&app.download.error),
            },
        })))
    })
    .await
}

#[derive(Deserialize)]
struct Find {
    q: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    mode: String,
}

async fn find(State(app): State<App>, Query(find): Query<Find>) -> Answer<Json<Value>> {
    work(&app, move |app, connection| {
        let query = find.q.trim();
        let query = &query[..query.floor_char_boundary(LONGEST_QUERY)];
        let by_meaning = find.mode != "fast" && !query.is_empty() && model::ready(&app.data);
        let vector = by_meaning.then(|| app.embedder.query(query)).transpose();
        let (vector, error) = match vector {
            Ok(vector) => (vector, None),
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        let hits = search::search(connection, query, vector.as_deref(), &find.kind)?;
        Ok(Json(
            json!({"hits": hits, "meaning": vector.is_some(), "error": error}),
        ))
    })
    .await
}

#[derive(Deserialize)]
struct List {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    offset: usize,
}

async fn items(State(app): State<App>, Query(list): Query<List>) -> Answer<Json<Vec<Value>>> {
    work(&app, move |_, connection| {
        let mut query = connection.prepare(
            "SELECT id, kind, title, location, site, changed_at, state, error,
                    (SELECT v.passage_id FROM previews v JOIN passages p ON p.id = v.passage_id
                     WHERE p.item_id = items.id ORDER BY p.seq LIMIT 1)
             FROM items WHERE (?1 = '' OR kind = ?1) AND (?2 = '' OR state = ?2)
             ORDER BY changed_at DESC, id DESC LIMIT ?3 OFFSET ?4",
        )?;
        let rows = query.query_map(
            params![list.kind, list.state, PAGE_SIZE, list.offset],
            |row| {
                Ok(json!({
                    "id": row.get::<_, i64>(0)?,
                    "kind": row.get::<_, String>(1)?,
                    "title": row.get::<_, String>(2)?,
                    "location": row.get::<_, String>(3)?,
                    "site": row.get::<_, String>(4)?,
                    "changed_at": row.get::<_, i64>(5)?,
                    "state": row.get::<_, String>(6)?,
                    "error": row.get::<_, Option<String>>(7)?,
                    "preview": row.get::<_, Option<i64>>(8)?,
                }))
            },
        )?;
        Ok(Json(rows.collect::<Result<_, _>>()?))
    })
    .await
}

async fn item(State(app): State<App>, UrlPath(id): UrlPath<i64>) -> Answer<Json<Value>> {
    work(&app, move |_, connection| {
        let found = connection
            .query_row(
                "SELECT kind, title, location, site, author, description, changed_at, size, error, visits
                 FROM items WHERE id = ?1",
                [id],
                |row| {
                    Ok(json!({
                        "id": id,
                        "kind": row.get::<_, String>(0)?,
                        "title": row.get::<_, String>(1)?,
                        "location": row.get::<_, String>(2)?,
                        "site": row.get::<_, String>(3)?,
                        "author": row.get::<_, String>(4)?,
                        "description": row.get::<_, String>(5)?,
                        "changed_at": row.get::<_, i64>(6)?,
                        "size": row.get::<_, i64>(7)?,
                        "error": row.get::<_, Option<String>>(8)?,
                        "visits": row.get::<_, i64>(9)?,
                    }))
                },
            )
            .optional()?;
        let mut found = found.context("this item is no longer in MindCache")?;
        let mut query = connection.prepare(
            "SELECT id, text, seconds, EXISTS (SELECT 1 FROM previews WHERE passage_id = passages.id)
             FROM passages WHERE item_id = ?1 ORDER BY seq LIMIT ?2",
        )?;
        let passages = query.query_map(params![id, SHOWN_PASSAGES], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "text": row.get::<_, String>(1)?,
                "seconds": row.get::<_, Option<f64>>(2)?,
                "preview": row.get::<_, bool>(3)?,
            }))
        })?;
        found["passages"] = passages.collect::<Result<Vec<_>, _>>()?.into();
        Ok(Json(found))
    })
    .await
}

async fn remove_item(State(app): State<App>, UrlPath(id): UrlPath<i64>) -> Answer<StatusCode> {
    work(&app, move |_, connection| {
        let removed =
            connection.execute("DELETE FROM items WHERE id = ?1 AND kind = 'page'", [id])?;
        ensure!(removed == 1, "only saved pages can be removed one by one");
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

fn approved_file(connection: &Connection, id: i64) -> Result<(String, PathBuf)> {
    let found: Option<(String, String)> = connection
        .query_row(
            "SELECT kind, location FROM items WHERE id = ?1 AND kind <> 'page'",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let (kind, location) = found.context("this file is no longer in MindCache")?;
    let path = PathBuf::from(location);
    ensure!(
        index::inside_a_folder(connection, &path)?,
        "this file is outside your folders"
    );
    Ok((kind, path))
}

async fn file(
    State(app): State<App>,
    UrlPath(id): UrlPath<i64>,
    request: Request,
) -> Answer<Response> {
    let (kind, path) = work(&app, move |_, connection| approved_file(connection, id)).await?;
    if kind == "document" {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    let response = ServeFile::new(path)
        .oneshot(request)
        .await
        .context("this file could not be read")?;
    Ok(response.into_response())
}

#[derive(Deserialize)]
struct Open {
    #[serde(default)]
    folder: bool,
}

async fn open(
    State(app): State<App>,
    UrlPath(id): UrlPath<i64>,
    Json(open): Json<Open>,
) -> Answer<StatusCode> {
    work(&app, move |_, connection| {
        let (_, path) = approved_file(connection, id)?;
        if open.folder || !desktop::safe_to_open(&path) {
            desktop::show_in_folder(&path)?;
        } else {
            desktop::open_file(&path)?;
        }
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

async fn preview(State(app): State<App>, UrlPath(id): UrlPath<i64>) -> Answer<Response> {
    let jpeg: Option<Vec<u8>> = work(&app, move |_, connection| {
        let jpeg = connection.query_row(
            "SELECT jpeg FROM previews WHERE passage_id = ?1",
            [id],
            |row| row.get(0),
        );
        Ok(jpeg.optional()?)
    })
    .await?;
    let headers = [
        (header::CONTENT_TYPE, "image/jpeg"),
        (
            header::CACHE_CONTROL,
            "private, max-age=31536000, immutable",
        ),
    ];
    Ok(match jpeg {
        Some(jpeg) => (headers, jpeg).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    })
}

async fn folders(State(app): State<App>) -> Answer<Json<Vec<Value>>> {
    work(&app, |_, connection| {
        let mut query = connection.prepare(
            "SELECT f.id, f.path, count(i.id), coalesce(sum(i.state = 'pending'), 0)
             FROM folders f LEFT JOIN items i ON i.folder_id = f.id GROUP BY f.id ORDER BY f.path",
        )?;
        let rows = query.query_map([], |row| {
            let path: String = row.get(1)?;
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "available": Path::new(&path).is_dir(),
                "path": path,
                "items": row.get::<_, i64>(2)?,
                "unread": row.get::<_, i64>(3)?,
            }))
        })?;
        Ok(Json(rows.collect::<Result<_, _>>()?))
    })
    .await
}

#[derive(Deserialize)]
struct Folder {
    path: PathBuf,
}

async fn add_folder(State(app): State<App>, Json(folder): Json<Folder>) -> Answer<StatusCode> {
    work(&app, move |app, connection| {
        scan::add_folder(connection, &folder.path)?;
        app.index.scan_now();
        Ok(StatusCode::CREATED)
    })
    .await
}

async fn remove_folder(State(app): State<App>, UrlPath(id): UrlPath<i64>) -> Answer<StatusCode> {
    work(&app, move |app, connection| {
        connection.execute("DELETE FROM folders WHERE id = ?1", [id])?;
        app.index.scan_now();
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

#[derive(Deserialize)]
struct Browse {
    path: Option<PathBuf>,
}

async fn browse(Query(browse): Query<Browse>) -> Answer<Json<Value>> {
    let result = tokio::task::spawn_blocking(move || match browse.path {
        Some(path) => subfolders(&path),
        None => Ok(starting_points()),
    });
    Ok(Json(result.await.context("the request stopped")??))
}

fn entry(path: &Path) -> Option<Value> {
    let name = path.file_name().unwrap_or(path.as_os_str()).to_str()?;
    Some(json!({"name": name, "path": path.to_str()?}))
}

fn starting_points() -> Value {
    let usual = [
        dirs::picture_dir(),
        dirs::document_dir(),
        dirs::video_dir(),
        dirs::download_dir(),
        dirs::desktop_dir(),
        dirs::home_dir(),
    ];
    let mut paths: Vec<PathBuf> = usual
        .into_iter()
        .flatten()
        .filter(|path| path.is_dir())
        .collect();
    if cfg!(windows) {
        paths.extend(
            ('C'..='Z')
                .map(|letter| PathBuf::from(format!("{letter}:\\")))
                .filter(|path| path.is_dir()),
        );
    }
    json!({"path": null, "parent": null, "folders": paths.iter().filter_map(|path| entry(path)).collect::<Vec<_>>()})
}

fn subfolders(path: &Path) -> Result<Value> {
    let path = scan::real_path(path).context("this folder does not exist")?;
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&path)
        .context("this folder cannot be opened")?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with(['.', '$']))
        .map(|entry| entry.path())
        .collect();
    paths.sort_by_key(|path| path.to_string_lossy().to_lowercase());
    Ok(json!({
        "path": path,
        "parent": path.parent(),
        "folders": paths.iter().filter_map(|path| entry(path)).collect::<Vec<_>>(),
    }))
}

#[derive(Deserialize)]
#[serde(default)]
#[derive(Default)]
struct NewPage {
    url: String,
    title: String,
    site: String,
    author: String,
    description: String,
    text: String,
    html: String,
    automatic: bool,
}

fn clean_address(address: &str) -> Result<Url> {
    ensure!(address.len() <= LONGEST_ADDRESS, "this address is too long");
    let mut url = Url::parse(address).context("this address is not valid")?;
    ensure!(
        matches!(url.scheme(), "http" | "https"),
        "only web pages can be saved"
    );
    let _ = url.set_username("");
    let _ = url.set_password(None);
    if !url
        .fragment()
        .is_some_and(|part| part.starts_with([':', '/', '!']))
    {
        url.set_fragment(None);
    }
    let tracks = |name: &str| name.starts_with("utm_") || matches!(name, "fbclid" | "gclid");
    if url.query_pairs().any(|(name, _)| tracks(&name)) {
        let kept: Vec<(String, String)> = url
            .query_pairs()
            .filter(|(name, _)| !tracks(name))
            .map(|(name, value)| (name.into(), value.into()))
            .collect();
        url.set_query(None);
        if !kept.is_empty() {
            url.query_pairs_mut().extend_pairs(kept);
        }
    }
    Ok(url)
}

async fn save_page(State(app): State<App>, Json(page): Json<NewPage>) -> Answer<Json<Value>> {
    work(&app, move |app, connection| {
        let url = clean_address(&page.url)?;
        if page.automatic {
            let settings = Settings::load(connection)?;
            if !settings.automatic || settings.paused || settings.excludes(&url) {
                return Ok(Json(json!({"saved": false})));
            }
        }
        let text = if page.html.is_empty() {
            page.text
        } else {
            web::readable(&page.html).text
        };
        let id = index::save_page(
            connection,
            &index::Page {
                url: url.as_str(),
                title: page.title.trim(),
                site: page.site.trim(),
                author: page.author.trim(),
                description: page.description.trim(),
                text: &text,
            },
        )?;
        app.index.wake();
        Ok(Json(json!({"saved": true, "id": id})))
    })
    .await
}

async fn download(State(app): State<App>) -> StatusCode {
    thread::spawn(move || {
        app.download.run(&app.data);
        if let Some(error) = &*lock(&app.download.error) {
            app.log(&format!("model download: {error}"));
        }
        app.index.wake();
    });
    StatusCode::ACCEPTED
}

async fn rescan(State(app): State<App>) -> StatusCode {
    app.index.scan_now();
    StatusCode::ACCEPTED
}

async fn show_graph(State(app): State<App>) -> Answer<Json<graph::Graph>> {
    work(&app, |_, connection| Ok(Json(graph::build(connection)?))).await
}

async fn quit(State(app): State<App>) -> StatusCode {
    app.log("closed from the app");
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        std::process::exit(0);
    });
    StatusCode::ACCEPTED
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(headers: &[(&'static str, &'static str)], method: &Method, path: &str) -> bool {
        let headers = headers
            .iter()
            .map(|(name, value)| ((*name).parse().unwrap(), HeaderValue::from_static(value)));
        allowed(
            &HeaderMap::from_iter(headers.collect::<Vec<_>>()),
            method,
            path,
            4765,
        )
    }

    #[test]
    fn websites_cannot_reach_the_service() {
        let host = ("host", "127.0.0.1:4765");
        let search = "/api/search";
        assert!(asks(&[host], &Method::GET, search));
        assert!(asks(
            &[host, ("sec-fetch-site", "same-origin")],
            &Method::GET,
            search
        ));
        assert!(asks(
            &[host, ("origin", "http://127.0.0.1:4765")],
            &Method::POST,
            search
        ));
        assert!(asks(&[host, ("origin", EXTENSION)], &Method::POST, search));
        assert!(asks(
            &[host, ("sec-fetch-site", "cross-site")],
            &Method::GET,
            "/"
        ));

        assert!(!asks(
            &[("host", "evil.example:4765")],
            &Method::GET,
            search
        ));
        assert!(!asks(
            &[host, ("origin", "https://evil.example")],
            &Method::POST,
            search
        ));
        assert!(!asks(&[host, ("origin", "null")], &Method::POST, search));
        assert!(!asks(
            &[host, ("origin", "chrome-extension://another")],
            &Method::GET,
            search
        ));
        assert!(!asks(
            &[host, ("sec-fetch-site", "cross-site")],
            &Method::GET,
            search
        ));
        assert!(!asks(&[], &Method::GET, search));
    }

    #[test]
    fn excluded_sites_match_domains_and_paths() {
        let settings = Settings {
            excluded: vec!["bank.com".into(), "google.com/search".into()],
            ..Settings::default()
        };
        let excludes = |url: &str| settings.excludes(&Url::parse(url).unwrap());
        assert!(excludes("https://bank.com/") && excludes("https://my.bank.com/account"));
        assert!(excludes("https://www.google.com/search?q=x"));
        assert!(!excludes("https://notbank.com/") && !excludes("https://docs.google.com/document"));
    }

    #[test]
    fn addresses_lose_secrets_and_anchors() {
        assert_eq!(
            clean_address("https://ann:pw@example.com/a#part")
                .unwrap()
                .as_str(),
            "https://example.com/a"
        );
        assert_eq!(
            clean_address("https://example.com/#/inbox")
                .unwrap()
                .as_str(),
            "https://example.com/#/inbox"
        );
        assert_eq!(
            clean_address("https://example.com/a?utm_source=mail&id=7&fbclid=x")
                .unwrap()
                .as_str(),
            "https://example.com/a?id=7"
        );
        assert!(clean_address("file:///etc/passwd").is_err());
    }
}
