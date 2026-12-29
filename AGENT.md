# AGENT.md

Rules for anyone changing this repository. `PLAN.md` holds the design and the numbers behind it.

## Code

- Write the simplest code that fully solves the problem. No speculative options, layers or wrappers.
- No comments or docstrings. Names and structure explain the code; reasons go in `PLAN.md` or the commit message. Workflow and ignore files are the exception.
- Full words for names, early returns, short functions. No `unsafe`, no `any`, no inline lint suppressions.
- One way to do each thing. Remove what you replace, including its route, test, doc line and dependency.
- Validate at the boundary (HTTP, files, model output) and trust internal calls. Log once, at the boundary.
- A new dependency needs a reason in the commit message.

## Search model

- The only model is `google/embeddinggemma-2`, as the q4 ONNX files pinned by checksum in `src/model.rs`. No setting, fallback or second provider.
- Never run it in float16.
- Changing the model, its files, the prompts or the vector size means raising `VERSION` in `src/model.rs`, which rebuilds the vectors.
- The model lives only in the worker process, and only while there is work. Never load it in the main process.

## Privacy

- No telemetry. The only outbound requests are the model download and fetching a page the user saved.
- Listen on `127.0.0.1` only, and keep the origin check in `src/api.rs`.
- Read files only inside approved folders, after resolving the real path. Keep the default exclusions in `src/scan.rs`.
- Never change, move or delete a user's file.

## Tests

- New logic leaves a test that uses real SQLite and real files. Only the network and the model are left out.
- CI builds and tests on Linux and Windows. `benchmarks/run.py` checks search quality against a running app.

## Commits

`type(scope): imperative summary`, small, one concern each. Ask before force-pushing, publishing or deleting user data.
