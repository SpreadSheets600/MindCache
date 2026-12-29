use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
};

use anyhow::{Context, Result, bail, ensure};
use image::{
    DynamicImage, ImageDecoder, ImageReader, Rgb, RgbImage,
    codecs::jpeg::JpegEncoder,
    imageops::{self, FilterType},
    metadata::Orientation,
};

const PREVIEW_SIDE: u32 = 448;
const PREVIEW_QUALITY: u8 = 78;
const SMALLEST_SIDE: u32 = 32;

const PATCH: u32 = 16;
const BLOCK: u32 = 48;
const IMAGE_TOKENS: u32 = 70;
pub const PATCH_VALUES: usize = (PATCH * PATCH * 3) as usize;

const FRAME_LIMIT: f64 = 120.0;
const FRAME_GAP_SECONDS: f64 = 8.0;
const DUPLICATE_DIFFERENCE: u32 = 6;
const DARKEST_FRAME: u32 = 12;

pub struct Patches {
    pub count: usize,
    pub values: Vec<f32>,
    pub positions: Vec<i64>,
}

pub fn patches(jpeg: &[u8]) -> Result<Patches> {
    let image = image::load_from_memory(jpeg)?.into_rgb8();
    let (width, height) = model_size(image.width(), image.height());
    let image = imageops::resize(&image, width, height, FilterType::CatmullRom);
    let (columns, rows) = (width / PATCH, height / PATCH);
    let count = (columns * rows) as usize;
    let mut values = Vec::with_capacity(count * PATCH_VALUES);
    let mut positions = Vec::with_capacity(count * 2);
    for row in 0..rows {
        for column in 0..columns {
            positions.extend([i64::from(column), i64::from(row)]);
            for y in 0..PATCH {
                for x in 0..PATCH {
                    let pixel = image.get_pixel(column * PATCH + x, row * PATCH + y);
                    values.extend(pixel.0.map(|value| f32::from(value) / 255.0));
                }
            }
        }
    }
    Ok(Patches {
        count,
        values,
        positions,
    })
}

fn model_size(width: u32, height: u32) -> (u32, u32) {
    let budget = f64::from(IMAGE_TOKENS * BLOCK * BLOCK);
    let scale = (budget / (f64::from(width) * f64::from(height))).sqrt();
    let side = |length: u32| {
        let blocks = (f64::from(length) * scale / f64::from(BLOCK)) as u32;
        blocks.clamp(1, IMAGE_TOKENS) * BLOCK
    };
    (side(width), side(height))
}

pub fn image_preview(path: &Path) -> Result<Option<Vec<u8>>> {
    let mut decoder = ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()?;
    let (width, height) = decoder.dimensions();
    if width.min(height) < SMALLEST_SIDE {
        return Ok(None);
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder)?;
    if width.max(height) > PREVIEW_SIDE {
        image = image.resize(PREVIEW_SIDE, PREVIEW_SIDE, FilterType::Triangle);
    }
    image.apply_orientation(orientation);
    Ok(Some(encode(&on_white(&image))?))
}

fn on_white(image: &DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.to_rgb8();
    }
    let source = image.to_rgba8();
    RgbImage::from_fn(source.width(), source.height(), |x, y| {
        let [red, green, blue, alpha] = source.get_pixel(x, y).0.map(u32::from);
        Rgb([red, green, blue].map(|value| ((value * alpha + 255 * (255 - alpha)) / 255) as u8))
    })
}

fn encode(image: &RgbImage) -> Result<Vec<u8>> {
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, PREVIEW_QUALITY).encode_image(image)?;
    Ok(jpeg)
}

pub struct Frame {
    pub seconds: f64,
    pub preview: Vec<u8>,
}

pub fn ffmpeg(data: &Path) -> Option<PathBuf> {
    let local = data.join(if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    });
    let program = if local.is_file() {
        local
    } else {
        "ffmpeg".into()
    };
    quiet(&program)
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
        .then_some(program)
}

pub fn video_frames(ffmpeg: &Path, video: &Path) -> Result<Vec<Frame>> {
    let duration = duration(ffmpeg, video)?;
    let gap = (duration / FRAME_LIMIT).max(FRAME_GAP_SECONDS);
    let keyframes = sample(ffmpeg, video, gap, true)?;
    if keyframes.len() < 2 && duration > gap * 2.0 {
        return sample(ffmpeg, video, gap, false);
    }
    Ok(keyframes)
}

fn duration(ffmpeg: &Path, video: &Path) -> Result<f64> {
    let output = quiet(ffmpeg)
        .args([
            "-hide_banner",
            "-nostdin",
            "-protocol_whitelist",
            "file,pipe",
            "-i",
        ])
        .arg(video)
        .output()?;
    let report = String::from_utf8_lossy(&output.stderr);
    let stamp = report
        .split_once("Duration: ")
        .and_then(|(_, rest)| rest.split_once(','))
        .context("this file is not a readable video")?
        .0;
    Ok(stamp
        .split(':')
        .filter_map(|part| part.trim().parse::<f64>().ok())
        .fold(0.0, |total, part| total * 60.0 + part))
}

fn sample(ffmpeg: &Path, video: &Path, gap: f64, keyframes: bool) -> Result<Vec<Frame>> {
    let filter = format!(
        "select='isnan(prev_selected_t)+gte(t-prev_selected_t,{gap:.2})',\
         scale={PREVIEW_SIDE}:{PREVIEW_SIDE}:force_original_aspect_ratio=decrease,showinfo"
    );
    let mut command = quiet(ffmpeg);
    command.args([
        "-hide_banner",
        "-nostdin",
        "-protocol_whitelist",
        "file,pipe",
    ]);
    if keyframes {
        command.args(["-skip_frame", "nokey"]);
    }
    let mut child = command
        .arg("-i")
        .arg(video)
        .args(["-an", "-sn", "-dn", "-fps_mode", "vfr", "-vf", &filter])
        .args(["-f", "image2pipe", "-c:v", "ppm", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let report = child.stderr.take().context("ffmpeg gave no report")?;
    let stamps = thread::spawn(move || frame_times(BufReader::new(report)));
    let mut pictures = BufReader::new(child.stdout.take().context("ffmpeg gave no pictures")?);

    let mut kept: Vec<(usize, Vec<u8>)> = Vec::new();
    let mut last: Option<Vec<u8>> = None;
    let mut index = 0;
    while let Some(picture) = read_ppm(&mut pictures)? {
        let shape = imageops::resize(&imageops::grayscale(&picture), 16, 16, FilterType::Triangle)
            .into_raw();
        if !too_dark(&shape) && last.as_ref().is_none_or(|last| differs(last, &shape)) {
            kept.push((index, encode(&picture)?));
            last = Some(shape);
        }
        index += 1;
    }
    child.wait()?;
    let stamps = stamps.join().unwrap_or_default();
    ensure!(index > 0, "no pictures could be read from this video");
    Ok(kept
        .into_iter()
        .map(|(index, preview)| Frame {
            seconds: stamps.get(index).copied().unwrap_or_default(),
            preview,
        })
        .collect())
}

fn too_dark(shape: &[u8]) -> bool {
    shape.iter().copied().map(u32::from).sum::<u32>() < DARKEST_FRAME * shape.len() as u32
}

fn differs(last: &[u8], shape: &[u8]) -> bool {
    let difference: u32 = last
        .iter()
        .zip(shape)
        .map(|(&a, &b)| u32::from(a.abs_diff(b)))
        .sum();
    difference >= DUPLICATE_DIFFERENCE * shape.len() as u32
}

fn frame_times(report: impl BufRead) -> Vec<f64> {
    report
        .split(b'\n')
        .map_while(Result::ok)
        .filter_map(|line| {
            let line = String::from_utf8_lossy(&line).into_owned();
            let (_, rest) = line.split_once("pts_time:")?;
            rest.split_whitespace().next()?.parse().ok()
        })
        .collect()
}

fn read_ppm(input: &mut impl BufRead) -> Result<Option<RgbImage>> {
    let mut header = [String::new(), String::new(), String::new()];
    for line in &mut header {
        if input.read_line(line)? == 0 {
            return Ok(None);
        }
    }
    let mut sides = header[1]
        .split_whitespace()
        .filter_map(|side| side.parse::<u32>().ok());
    let (Some(width), Some(height)) = (sides.next(), sides.next()) else {
        bail!("ffmpeg returned an unexpected picture");
    };
    ensure!(
        header[0].trim() == "P6" && width * height > 0,
        "ffmpeg returned an unexpected picture"
    );
    let mut pixels = vec![0; (width * height * 3) as usize];
    input.read_exact(&mut pixels)?;
    Ok(RgbImage::from_raw(width, height, pixels))
}

#[cfg(windows)]
pub fn quiet(program: &Path) -> Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

#[cfg(not(windows))]
pub fn quiet(program: &Path) -> Command {
    Command::new(program)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_size_stays_inside_the_token_budget() {
        for (width, height) in [(4000, 3000), (448, 252), (100, 5000), (48, 48)] {
            let (width, height) = model_size(width, height);
            assert_eq!((width % BLOCK, height % BLOCK), (0, 0));
            assert!(
                width * height <= IMAGE_TOKENS * BLOCK * BLOCK,
                "{width}x{height}"
            );
        }
    }

    #[test]
    fn patches_follow_rows_then_columns() {
        let picture =
            RgbImage::from_fn(
                384,
                384,
                |x, _| if x < 192 { Rgb([255; 3]) } else { Rgb([0; 3]) },
            );
        let patches = patches(&encode(&picture).unwrap()).unwrap();
        assert_eq!(patches.values.len(), patches.count * PATCH_VALUES);
        assert_eq!(patches.positions[..4], [0, 0, 1, 0]);
        assert!(patches.values[0] > 0.9);
        let columns = patches
            .positions
            .chunks(2)
            .position(|place| place[1] == 1)
            .unwrap();
        assert!(patches.values[(columns - 1) * PATCH_VALUES] < 0.1);
    }

    #[test]
    fn frame_report_and_pictures_are_read() {
        let report =
            b"  Duration: 00:01\n[showinfo] n: 0 pts_time:0 x\n[showinfo] n: 1 pts_time:8.25 x\n";
        assert_eq!(frame_times(report.as_slice()), [0.0, 8.25]);
        let mut stream = b"P6\n2 1\n255\nabcdef".as_slice();
        assert_eq!(read_ppm(&mut stream).unwrap().unwrap().dimensions(), (2, 1));
        assert!(read_ppm(&mut stream).unwrap().is_none());
    }
}
