# Design

MindCache is one Rust program and a small browser extension.

```
extension ──┐                    ┌── files worker ── ffmpeg
            ├── mindcache ───────┤
browser UI ─┘   127.0.0.1:4765   └── model worker ── EmbeddingGemma 2
                     │
                 mindcache.db
```

- **Service** (`src/main.rs`, `src/api.rs`): serves the interface in `ui/` and a JSON API. It watches folders and owns the database.
- **Files worker** (`src/worker.rs`): reads one file at a time in its own process. A damaged file can crash or hang it without taking the service down.
- **Model worker**: loads the model on the first search or new item and exits after a minute without work. Ending the process is the only way to return all of the memory to the system.

## Indexing

1. `src/scan.rs` compares approved folders with the database by time and size.
2. `src/extract.rs`, `src/media.rs` and `src/web.rs` turn an item into passages of text and small previews. From here words are searchable.
3. `src/index.rs` turns the passages into vectors. This reads only the database, so it can stop and continue at any time.

A video is sampled at its keyframes, spread evenly over its length. Dark and repeated frames are dropped. Each remaining frame is indexed like an image and remembers its time.

## Search

`src/search.rs` ranks by words (SQLite FTS5) and by meaning (a scan of every vector), then joins both by reciprocal rank. The interface asks twice: words answer at once, and the full answer follows when the model has loaded. Vectors have 768 dimensions stored as one byte each, so 100,000 passages take 77 MB and a scan needs no separate index.

## Decisions

| Decision | Reason |
| --- | --- |
| EmbeddingGemma 2, q4 ONNX on the CPU | One vector space for text and images, runs on any laptop, about 400 MB while in use |
| Model in a child process | Memory returns to the system when it stops |
| SQLite for everything | One file, no server, words and vectors in the same transaction |
| Interface in the user's browser | No bundled browser engine and no desktop toolkit |
| ffmpeg used when installed | Only videos need it, and it is large |
| Page extraction in the extension | It sees pages the way the user does, including signed-in ones |

## Limits

- HEIC, AVIF and scanned PDFs without text are not read.
- Reddit refuses requests from programs, so Reddit pages are saved only through the extension.
- Another account on the same computer can reach the service while it runs.
