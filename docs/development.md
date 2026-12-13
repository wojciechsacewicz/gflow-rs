# Development

Use stable Rust with rustfmt and Clippy, Node for JavaScript syntax checks, and FFmpeg with ffprobe and H.264 support. On Windows run `cargo clippy --locked --all-targets -- -D warnings` and `cargo test --locked` from PowerShell. The executable embeds the browser scripts. It doesn't need Node or Python at runtime.

## Everyday checks

```sh
./scripts/setup-worktree
./scripts/check --worktree
./scripts/check --since origin/main
```

These checks don't require Google credentials. Leave `GFLOW_RS_VIDEO_BUDGET` unset for the tests. The default tests exercise real CLI and MCP processes, validation, pause handling, diagnostics, and media checks.

## Isolated Chrome checks

On Linux use a network namespace with only loopback up, a temporary HOME, Chrome, Xvfb and xauth. On macOS and Windows the same command runs headless with disposable profiles against local fixtures. These desktop tests do not provide OS-level network isolation.

```sh
cargo test --locked --offline --bin gflow-rs -- --ignored --test-threads=1
```

The suite starts real Chrome against local pages. It covers display cleanup, localStorage across cold starts, delayed responses, request deadlines, asset selection, consent dialogs, settings, changes to a draft before submit, export offers and verified downloads. It never authenticates with Google. Layout fixtures can diverge from Flow.

## How a job travels

CLI and stdio MCP converge in `run`. Dispatch validates before starting a worker and again after acquiring the private queue. Local operations finish without Chrome. The worker opens one browser per online request.

Generation reserves a UUID before editing the draft. The local receipt moves from `preparing` to `submission_uncertain` before the click. A batch row also checks ownership and cancellation at this boundary. Recovery needs positive evidence, including a matching submission response before media attribution. Missing replies leave the job uncertain. Avoid automatic retries across this boundary.

The catalog stores IDs separately from the completion receipt so delivery can resume without generating again. Each operation owns its state transitions and uses the same durable status writer. Preserve the command and MCP contracts together when changing a request.

## Live checks

Keep ignored tests scoped by name. Some open Google in a browser. Use a dedicated test profile and review access before running them.

- `signed_out_stops` uses an empty disposable profile.
- `live_project_settings` reads menus and changes project settings without submitting.
- `sequential_processes_use_the_same_profile_and_stop` lists models twice and stops the local worker.

The signed-in tests read the project UUID from `GFLOW_RS_TEST_PROJECT`. Run one with `cargo test --locked --test cli live_project_settings -- --ignored`.

The separate `actual_pause_blocks_submission` test needs a copy of an existing pause and refusal report in a disposable HOME, with `GFLOW_RS_REFUSED_JOB` and `GFLOW_RS_TEST_PROJECT` set. It checks that an attempt stops locally. Never create a live refusal to run a test.

## Package a release

Use `node scripts/package-native.mjs` to build an archive for the current host. From a clean Linux checkout, run `./scripts/check --full` and `./scripts/package`. The packaging script remaps local build paths, checks tracked files and the executable for common credential and path patterns, and normalizes archive ownership. It compares the archived executable to the build and verifies SHA-256 checksums. Distribute the resulting archives. A regular Cargo build can include local paths. Find the artifacts under `target/packages/VERSION/`. Publish from the verified commit only after CI passes. Keep any unverified signed-in paths explicit in the release notes.
