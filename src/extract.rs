use std::{
    borrow::Cow,
    fs::{self, File},
    io::Read,
    panic,
    path::Path,
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use quick_xml::{Reader, events::Event};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{media, web, worker::Reply};

const CHUNK: usize = 1600;
const OVERLAP: usize = 240;
const LARGEST_TEXT: u64 = 25 * 1024 * 1024;
const LARGEST_PART: u64 = 100 * 1024 * 1024;
pub const NEEDS_FFMPEG: &str = "ffmpeg is needed to look inside videos";

#[derive(Default, Serialize, Deserialize)]
pub struct Passage {
    pub text: String,
    pub seconds: Option<f64>,
    #[serde(skip)]
    pub preview: Vec<u8>,
    preview_size: usize,
}

impl Passage {
    pub fn text(text: String) -> Self {
        Self {
            text,
            ..Self::default()
        }
    }

    pub fn at(seconds: f64, text: String) -> Self {
        Self {
            text,
            seconds: Some(seconds),
            ..Self::default()
        }
    }

    fn picture(seconds: Option<f64>, preview: Vec<u8>) -> Self {
        Self {
            seconds,
            preview,
            ..Self::default()
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Extracted {
    pub title: String,
    pub site: String,
    pub author: String,
    pub description: String,
    pub note: Option<String>,
    pub passages: Vec<Passage>,
}

pub fn extract(data: &Path, kind: &str, location: &str) -> Result<Extracted> {
    let path = Path::new(location);
    match kind {
        "page" => web::fetch(location),
        "document" => Ok(Extracted {
            passages: passages(&document_text(path)?),
            ..Extracted::default()
        }),
        "image" => Ok(Extracted {
            passages: media::image_preview(path)?
                .map(|preview| Passage::picture(None, preview))
                .into_iter()
                .collect(),
            ..Extracted::default()
        }),
        "video" => {
            let Some(ffmpeg) = media::ffmpeg(data) else {
                return Ok(Extracted {
                    note: Some(NEEDS_FFMPEG.to_owned()),
                    ..Extracted::default()
                });
            };
            let frames = media::video_frames(&ffmpeg, path)?;
            Ok(Extracted {
                passages: frames
                    .into_iter()
                    .map(|frame| Passage::picture(Some(frame.seconds), frame.preview))
                    .collect(),
                ..Extracted::default()
            })
        }
        other => bail!("cannot read {other}"),
    }
}

pub fn pack(mut extracted: Extracted) -> Result<(Value, Vec<u8>)> {
    let mut body = Vec::new();
    for passage in &mut extracted.passages {
        passage.preview_size = passage.preview.len();
        body.append(&mut passage.preview);
    }
    Ok((serde_json::to_value(extracted)?, body))
}

pub fn unpack(reply: Reply) -> Result<Extracted> {
    let mut extracted: Extracted = serde_json::from_value(reply.header)?;
    let mut rest = reply.body.as_slice();
    for passage in &mut extracted.passages {
        let (preview, next) = rest
            .split_at_checked(passage.preview_size)
            .context("the worker sent an incomplete picture")?;
        passage.preview = preview.to_vec();
        rest = next;
    }
    Ok(extracted)
}

fn document_text(path: &Path) -> Result<String> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_lowercase();
    match extension.as_str() {
        "pdf" => pdf_text(&fs::read(path)?),
        "docx" => office_text(path, |name| name == "word/document.xml", "p"),
        "pptx" => office_text(path, |name| name.starts_with("ppt/slides/slide"), "p"),
        "xlsx" => office_text(path, |name| name == "xl/sharedStrings.xml", "si"),
        "html" | "htm" => Ok(web::readable(&plain_text(path)?).text),
        _ => plain_text(path),
    }
}

pub fn pdf_text(bytes: &[u8]) -> Result<String> {
    let text = panic::catch_unwind(|| pdf_extract::extract_text_from_mem(bytes))
        .map_err(|_| anyhow!("this PDF could not be read"))??;
    ensure!(
        !text.trim().is_empty(),
        "this PDF has no text, only scanned pages"
    );
    Ok(text)
}

fn plain_text(path: &Path) -> Result<String> {
    ensure!(
        fs::metadata(path)?.len() <= LARGEST_TEXT,
        "this file is too large to read"
    );
    decode(&fs::read(path)?)
}

pub fn decode(bytes: &[u8]) -> Result<String> {
    let wide = |pair: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks()
            .0
            .iter()
            .map(|two| pair(*two))
            .collect();
        String::from_utf16_lossy(&units)
    };
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return Ok(wide(u16::from_le_bytes));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return Ok(wide(u16::from_be_bytes));
    }
    ensure!(!bytes.contains(&0), "this file does not contain text");
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    Ok(match str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().copied().map(char::from).collect(),
    })
}

fn office_text(path: &Path, wanted: fn(&str) -> bool, line: &str) -> Result<String> {
    let mut archive = zip::ZipArchive::new(File::open(path)?)?;
    let mut names: Vec<String> = archive
        .file_names()
        .filter_map(Result::ok)
        .filter(|name| wanted(name))
        .map(Cow::into_owned)
        .collect();
    names.sort_by_key(|name| (name.len(), name.clone()));
    let mut text = String::new();
    for name in names {
        let mut xml = String::new();
        archive
            .by_name(&name)?
            .take(LARGEST_PART)
            .read_to_string(&mut xml)?;
        xml_text(&xml, line, &mut text)?;
        text.push('\n');
    }
    Ok(text)
}

fn xml_text(xml: &str, line: &str, text: &mut String) -> Result<()> {
    let mut reader = Reader::from_str(xml);
    let mut inside = false;
    loop {
        match reader.read_event()? {
            Event::Start(tag) => inside = tag.local_name().as_ref() == "t",
            Event::Empty(tag) if matches!(tag.local_name().as_ref(), "tab" | "br") => {
                text.push(' ')
            }
            Event::End(tag) => {
                inside = false;
                if tag.local_name().as_ref() == line {
                    text.push_str("\n\n");
                }
            }
            Event::Text(part) if inside => text.push_str(&part),
            Event::GeneralRef(name) if inside => push_reference(&name, text),
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

pub fn push_reference(name: &quick_xml::events::BytesRef, text: &mut String) {
    if let Ok(Some(character)) = name.resolve_char_ref() {
        text.push(character);
    } else if let Some(known) = quick_xml::escape::resolve_predefined_entity(name) {
        text.push_str(known);
    }
}

pub fn passages(text: &str) -> Vec<Passage> {
    chunks(text).into_iter().map(Passage::text).collect()
}

fn chunks(text: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n");
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut position = 0;
    for line in text.split_inclusive('\n') {
        if line.trim().is_empty() {
            split_long(text[start..position].trim(), &mut pieces);
            start = position + line.len();
        }
        position += line.len();
    }
    split_long(text[start..].trim(), &mut pieces);

    let mut chunks = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for piece in pieces {
        let length: usize = current.iter().map(|part| part.len()).sum();
        if !current.is_empty() && length + piece.len() > CHUNK {
            chunks.push(current.join("\n\n"));
            let mut kept = 0;
            let first = current
                .iter()
                .rposition(|part| {
                    kept += part.len();
                    kept > OVERLAP
                })
                .map_or(0, |index| index + 1);
            current.drain(..first);
        }
        current.push(piece);
    }
    if !current.is_empty() {
        chunks.push(current.join("\n\n"));
    }
    chunks
}

fn split_long<'a>(mut text: &'a str, pieces: &mut Vec<&'a str>) {
    while text.len() > CHUNK {
        let window = &text[..text.floor_char_boundary(CHUNK)];
        let cut = [
            window.rfind('\n'),
            window.rfind(". ").map(|dot| dot + 1),
            window.rfind(' '),
        ]
        .into_iter()
        .flatten()
        .max()
        .filter(|&cut| cut > 0)
        .unwrap_or(window.len());
        pieces.push(text[..cut].trim_end());
        text = text[cut..].trim_start();
    }
    if !text.is_empty() {
        pieces.push(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_keep_all_words_and_stay_short() {
        let text: String = (0..900)
            .map(|i| format!("word{i} {}", if i % 60 == 59 { "\r\n\r\n" } else { "" }))
            .collect();
        let chunks = chunks(&text);
        assert!(chunks.len() > 3);
        assert!(chunks.iter().all(|chunk| chunk.len() <= CHUNK + OVERLAP));
        let joined = chunks.join(" ");
        assert!((0..900).all(|i| {
            joined
                .split_whitespace()
                .any(|word| word == format!("word{i}"))
        }));
        assert!(
            super::chunks(&"é".repeat(5000))
                .iter()
                .all(|chunk| chunk.len() <= CHUNK)
        );
        assert!(super::chunks(" \n\n ").is_empty());
    }

    #[test]
    fn office_xml_becomes_paragraphs() {
        let xml = "<w:document><w:p><w:r><w:t>Tom &amp; Jerry</w:t><w:tab/><w:t>&#8364;5</w:t></w:r></w:p>\
                   <w:p><w:instrText>PAGE</w:instrText><w:t>Second</w:t></w:p></w:document>";
        let mut text = String::new();
        xml_text(xml, "p", &mut text).unwrap();
        assert_eq!(text, "Tom & Jerry €5\n\nSecond\n\n");
    }

    #[test]
    fn text_files_in_old_encodings_are_read() {
        assert_eq!(decode(b"\xFF\xFEh\0i\0").unwrap(), "hi");
        assert_eq!(decode(b"caf\xE9").unwrap(), "café");
        assert!(decode(b"\x7fELF\0\0").is_err());
    }

    #[test]
    fn previews_survive_the_trip_between_processes() {
        let extracted = Extracted {
            passages: vec![
                Passage::picture(Some(1.5), vec![1, 2]),
                Passage::text("words".into()),
                Passage::picture(None, vec![3]),
            ],
            ..Extracted::default()
        };
        let (header, body) = pack(extracted).unwrap();
        let back = unpack(Reply { header, body }).unwrap();
        assert_eq!(back.passages[0].preview, [1, 2]);
        assert_eq!(back.passages[2].preview, [3]);
        assert_eq!(back.passages[1].text, "words");
    }
}
