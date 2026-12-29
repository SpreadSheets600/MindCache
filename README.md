<div align="center">
  <img src=".github/image/Banner.png" alt="MindCache" />
</div>

# MindCache

Private search for your browser, files, images and videos. Describe what you remember, such as "receipt from the pizza place" or "the bridge at sunset", and MindCache finds the page, the document, the picture or the moment in a video.

Everything runs on your computer. The search model loads when you search and unloads a minute later, so MindCache needs very little memory the rest of the time.

## Install

1. Download the package for Windows or Linux from [Releases](https://github.com/SpreadSheets600/MindCache/releases) and unpack it.
2. Start `mindcache`. It opens in your browser at `http://127.0.0.1:4765`.
3. Press **Download** to get the search model, then choose the folders to search.

To search inside videos, install [ffmpeg](https://ffmpeg.org): `winget install ffmpeg` on Windows, or the `ffmpeg` package on Linux.

Linux needs glibc 2.38 or newer, such as Ubuntu 24.04.

### Browser extension

1. Unpack `mindcache-extension.zip`.
2. Open `chrome://extensions` in Chrome, Edge or Brave and turn on **Developer mode**.
3. Choose **Load unpacked** and select the folder.

| Shortcut | Action |
| --- | --- |
| `Ctrl+Shift+K` | Search on top of the current page |
| `Ctrl+Shift+S` | Save the current page |

Right-click a page, a link or selected text to save it. Automatic saving is off until you turn it on in Settings.

## What it reads

- **Pages:** articles, GitHub repositories, YouTube transcripts, posts on X, Google Docs you can open, and PDFs.
- **Documents:** PDF, Word, PowerPoint, Excel, Markdown, text and source code.
- **Images:** JPEG, PNG, WebP, GIF, BMP and TIFF.
- **Videos:** anything ffmpeg can open.

MindCache never changes your files. It skips hidden folders, keys, `.env` files and dependency folders.

## Your data

Pages, text, previews and vectors live in one database:

- Windows: `%LOCALAPPDATA%\MindCache`
- Linux: `~/.local/share/MindCache`

Quit MindCache and delete that folder to remove everything.

## Build

With Rust and [Bun](https://bun.sh):

```sh
cargo build --release
cd extension && bun install && bun run build
```

`MINDCACHE_DATA` and `MINDCACHE_PORT` run a second copy with its own data and port. [PLAN.md](PLAN.md) explains the design and [AGENT.md](AGENT.md) the rules for changes.

Icons by [Lucide](https://lucide.dev) (ISC licence).
