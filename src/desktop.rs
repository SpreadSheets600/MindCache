use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use anyhow::{Result, ensure};
use ureq::Agent;

#[cfg(windows)]
use crate::media::quiet;

const SAFE_TO_OPEN: [&str; 26] = [
    "pdf", "docx", "pptx", "xlsx", "txt", "md", "csv", "log", "jpg", "jpeg", "png", "webp", "gif",
    "bmp", "tif", "tiff", "mp4", "mkv", "webm", "mov", "avi", "m4v", "wmv", "flv", "mpg", "mpeg",
];

pub fn is_running(port: u16) -> bool {
    let agent: Agent = Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .into();
    agent
        .get(format!("http://127.0.0.1:{port}/api/status"))
        .call()
        .is_ok()
}

pub fn open_window(port: u16) {
    let address = format!("http://127.0.0.1:{port}/");
    let opened = browsers().iter().any(|browser| {
        Command::new(browser)
            .arg(format!("--app={address}"))
            .spawn()
            .is_ok()
    });
    if !opened {
        let _ = open_address(&address);
    }
}

pub fn safe_to_open(path: &Path) -> bool {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default();
    SAFE_TO_OPEN.contains(&extension.to_lowercase().as_str())
}

#[cfg(windows)]
fn browsers() -> Vec<PathBuf> {
    let roots: Vec<PathBuf> = ["ProgramFiles(x86)", "ProgramFiles", "LocalAppData"]
        .iter()
        .filter_map(|name| std::env::var_os(name).map(PathBuf::from))
        .collect();
    [
        r"Microsoft\Edge\Application\msedge.exe",
        r"Google\Chrome\Application\chrome.exe",
    ]
    .iter()
    .flat_map(|browser| roots.iter().map(move |root| root.join(browser)))
    .filter(|path| path.is_file())
    .collect()
}

#[cfg(not(windows))]
fn browsers() -> Vec<PathBuf> {
    [
        "google-chrome",
        "chromium",
        "chromium-browser",
        "microsoft-edge",
        "brave-browser",
    ]
    .map(PathBuf::from)
    .to_vec()
}

#[cfg(windows)]
fn open_address(address: &str) -> Result<()> {
    Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", address])
        .spawn()?;
    Ok(())
}

#[cfg(not(windows))]
fn open_address(address: &str) -> Result<()> {
    Command::new("xdg-open").arg(address).spawn()?;
    Ok(())
}

#[cfg(windows)]
pub fn open_file(path: &Path) -> Result<()> {
    Command::new("explorer").arg(path).spawn()?;
    Ok(())
}

#[cfg(not(windows))]
pub fn open_file(path: &Path) -> Result<()> {
    Command::new("xdg-open").arg(path).spawn()?;
    Ok(())
}

#[cfg(windows)]
pub fn show_in_folder(path: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    Command::new("explorer")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()?;
    Ok(())
}

#[cfg(not(windows))]
pub fn show_in_folder(path: &Path) -> Result<()> {
    open_file(path.parent().unwrap_or(path))
}

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

#[cfg(windows)]
pub fn starts_at_sign_in() -> bool {
    let output = quiet(Path::new("reg"))
        .args(["query", RUN_KEY, "/v", "MindCache"])
        .output();
    output.is_ok_and(|output| output.status.success())
}

#[cfg(windows)]
pub fn start_at_sign_in(start: bool) -> Result<()> {
    if start == starts_at_sign_in() {
        return Ok(());
    }
    let mut command = quiet(Path::new("reg"));
    if start {
        let program = format!("\"{}\" --background", std::env::current_exe()?.display());
        command.args([
            "add",
            RUN_KEY,
            "/v",
            "MindCache",
            "/t",
            "REG_SZ",
            "/f",
            "/d",
            &program,
        ]);
    } else {
        command.args(["delete", RUN_KEY, "/v", "MindCache", "/f"]);
    }
    ensure!(
        command.output()?.status.success(),
        "the sign-in setting could not be changed"
    );
    Ok(())
}

#[cfg(not(windows))]
fn autostart_file() -> Result<PathBuf> {
    let folder = dirs::config_dir();
    ensure!(folder.is_some(), "no folder for settings");
    Ok(folder
        .unwrap_or_default()
        .join("autostart/mindcache.desktop"))
}

#[cfg(not(windows))]
pub fn starts_at_sign_in() -> bool {
    autostart_file().is_ok_and(|file| file.is_file())
}

#[cfg(not(windows))]
pub fn start_at_sign_in(start: bool) -> Result<()> {
    if start == starts_at_sign_in() {
        return Ok(());
    }
    let file = autostart_file()?;
    if !start {
        std::fs::remove_file(file)?;
        return Ok(());
    }
    std::fs::create_dir_all(file.parent().unwrap_or(&file))?;
    let program = std::env::current_exe()?;
    std::fs::write(
        &file,
        format!(
            "[Desktop Entry]\nType=Application\nName=MindCache\nExec=\"{}\" --background\n",
            program.display()
        ),
    )?;
    Ok(())
}
