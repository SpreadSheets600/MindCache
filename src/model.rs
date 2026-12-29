use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};

use crate::embed::lock;

pub const VERSION: &str = "embeddinggemma-2/q4/768";
const SOURCE: &str = "https://huggingface.co/onnx-community/embeddinggemma-2-ONNX/resolve/daa72c51243991dfcaf9f9137d2c573d8f7790c0";

struct ModelFile {
    remote: &'static str,
    size: u64,
    sha256: &'static str,
}

const FILES: [ModelFile; 5] = [
    ModelFile {
        remote: "tokenizer.json",
        size: 32_170_510,
        sha256: "4d777ef5bdc1aa36227abdfb77c3e49e7b9c892d16e1b6bda41c393504828be4",
    },
    ModelFile {
        remote: "onnx/model_q4.onnx",
        size: 490_742,
        sha256: "f9eeba97acddf139b8ee2ddf04bc30dceafa88de93fadf74d7644e0d61a477a9",
    },
    ModelFile {
        remote: "onnx/model_q4.onnx_data",
        size: 174_028_800,
        sha256: "c3975f2d1ab7a1878ae31a7d7a9b7804a827aff3800b60dfceafce21cac3df49",
    },
    ModelFile {
        remote: "onnx/vision_encoder_q4.onnx",
        size: 159_400,
        sha256: "7ea284226d4938f0ad921ab091f1d80a9ca699aa802984ef5cd5eec4f4761d96",
    },
    ModelFile {
        remote: "onnx/vision_encoder_q4.onnx_data",
        size: 108_957_696,
        sha256: "0a9d6c927334f152a33dd90874f65d6ea5228999abe6a450d3f7813677fa704c",
    },
];

impl ModelFile {
    fn path(&self, data: &Path) -> PathBuf {
        let name = self.remote.rsplit('/').next().unwrap_or(self.remote);
        directory(data).join(name)
    }

    fn present(&self, data: &Path) -> bool {
        fs::metadata(self.path(data)).is_ok_and(|metadata| metadata.len() == self.size)
    }
}

pub fn directory(data: &Path) -> PathBuf {
    data.join("model")
}

pub fn ready(data: &Path) -> bool {
    FILES.iter().all(|file| file.present(data))
}

pub fn total_size() -> u64 {
    FILES.iter().map(|file| file.size).sum()
}

#[derive(Default)]
pub struct Download {
    pub active: AtomicBool,
    pub received: AtomicU64,
    pub error: Mutex<Option<String>>,
}

impl Download {
    pub fn run(&self, data: &Path) {
        if self.active.swap(true, Ordering::SeqCst) {
            return;
        }
        self.received.store(0, Ordering::SeqCst);
        *lock(&self.error) = None;
        let result = fs::create_dir_all(directory(data))
            .map_err(anyhow::Error::from)
            .and_then(|()| FILES.iter().try_for_each(|file| self.fetch(file, data)));
        if let Err(error) = result {
            *lock(&self.error) = Some(format!("{error:#}"));
        }
        self.active.store(false, Ordering::SeqCst);
    }

    fn fetch(&self, file: &ModelFile, data: &Path) -> Result<()> {
        if file.present(data) {
            self.received.fetch_add(file.size, Ordering::SeqCst);
            return Ok(());
        }
        let target = file.path(data);
        let partial = target.with_added_extension("part");
        let mut hash = Sha256::new();
        let mut done = match File::open(&partial) {
            Ok(mut existing) => std::io::copy(&mut existing, &mut HashWriter(&mut hash))?,
            Err(_) => 0,
        };
        if done > file.size {
            fs::remove_file(&partial)?;
            hash = Sha256::new();
            done = 0;
        }
        self.received.fetch_add(done, Ordering::SeqCst);
        if done < file.size {
            let mut response = ureq::get(format!("{SOURCE}/{}", file.remote))
                .header("Range", format!("bytes={done}-"))
                .call()?;
            let resumed = response.status().as_u16() == 206;
            if !resumed && done > 0 {
                self.received.fetch_sub(done, Ordering::SeqCst);
                hash = Sha256::new();
            }
            let mut output = OpenOptions::new()
                .create(true)
                .write(true)
                .append(resumed)
                .truncate(!resumed)
                .open(&partial)?;
            let mut body = response.body_mut().as_reader();
            let mut buffer = vec![0; 1 << 16];
            loop {
                let count = body.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                output.write_all(&buffer[..count])?;
                hash.update(&buffer[..count]);
                self.received.fetch_add(count as u64, Ordering::SeqCst);
            }
            output.sync_all()?;
        }
        let digest: String = hash
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if digest != file.sha256 {
            fs::remove_file(&partial)?;
        }
        ensure!(
            digest == file.sha256,
            "{} arrived damaged, please try again",
            file.remote
        );
        fs::rename(partial, target)?;
        Ok(())
    }
}

struct HashWriter<'a>(&'a mut Sha256);

impl Write for HashWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
