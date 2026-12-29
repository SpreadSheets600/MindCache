#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod api;
mod db;
mod desktop;
mod embed;
mod extract;
mod graph;
mod index;
mod media;
mod model;
mod scan;
mod search;
mod web;
mod worker;

use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    net::Ipv4Addr,
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
    thread,
};

use anyhow::{Context, Result, bail};

const PORT: u16 = 4765;
const LARGEST_LOG: u64 = 1024 * 1024;

pub struct Shared {
    pub data: PathBuf,
    pub port: u16,
    pub embedder: embed::Embedder,
    pub download: model::Download,
    pub index: index::State,
    pub extension_seen: AtomicBool,
}

pub type App = Arc<Shared>;

impl Shared {
    pub fn log(&self, message: &str) {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.data.join("mindcache.log"));
        if let Ok(mut file) = file {
            let _ = writeln!(file, "{} {message}", db::now() / 1000);
        }
    }
}

fn main() -> Result<()> {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    if let [mode, data] = arguments.as_slice()
        && mode == "worker"
    {
        return worker::serve(data.as_ref());
    }
    let background = arguments.iter().any(|argument| argument == "--background");
    let port = std::env::var("MINDCACHE_PORT")
        .ok()
        .and_then(|port| port.parse().ok())
        .unwrap_or(PORT);
    let data = match std::env::var_os("MINDCACHE_DATA") {
        Some(data) => data.into(),
        None => dirs::data_local_dir()
            .context("no folder for app data")?
            .join("MindCache"),
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let listener =
        match runtime.block_on(tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))) {
            Ok(listener) => listener,
            Err(error) if error.kind() == ErrorKind::AddrInUse => {
                if !desktop::is_running(port) {
                    bail!("port {port} is used by another program");
                }
                if !background {
                    desktop::open_window(port);
                }
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };

    fs::create_dir_all(&data)?;
    let log = data.join("mindcache.log");
    if fs::metadata(&log).is_ok_and(|details| details.len() > LARGEST_LOG) {
        fs::remove_file(&log)?;
    }
    db::prepare(&data)?;
    let paused = api::Settings::load(&db::open(&data)?)?.paused;
    let app: App = Arc::new(Shared {
        embedder: embed::Embedder::new(&data),
        download: model::Download::default(),
        index: index::State::new(paused),
        extension_seen: AtomicBool::new(false),
        data,
        port,
    });
    let indexing = app.clone();
    thread::spawn(move || {
        if let Err(error) = index::run(indexing.clone()) {
            indexing.log(&format!("indexing stopped: {error:#}"));
        }
    });
    if !background {
        desktop::open_window(port);
    }
    runtime.block_on(api::serve(app, listener))
}
