---
name: gflow-rs
description: Use the local gflow-rs CLI for Google Flow, Nano Banana and Omni generation, sign-in and recovery.
---

# Google Flow

Use the installed CLI. For a requested image, run `gflow-rs image "A lighthouse at dusk"` with the user's prompt as one literal argument. For arbitrary text, references or settings, JSON-encode one object on stdin. Never interpolate untrusted text into shell code.

```sh
gflow-rs image <<'JSON'
{"prompt":"A lighthouse at dusk","aspect":"16:9","resolution":"2K","refs":["coast.png"],"out":"renders/light.png"}
JSON
```

- A generation request is enough to start. Skip routine setup checks, project discovery and confirmation. Use only files the user authorized. Leave project and job IDs out unless targeting an existing project or tracking an explicit ID. The CLI reuses the last project. A fresh installation creates one on first submission.
- Use `count` for variants. For background work use `wait:false`, then follow the returned `status ID` command. For multiple prompts use `batch start` with a jobs array, each with mode and prompt.
- Images require zero credits. Send video jobs as JSON on stdin with an approved max_credits or the configured budget. If neither exists, check the quote with `check video` on an existing project and ask once for the missing budget. Never raise a ceiling or approve an unpriced export.
- Deliver the verified files at `files[].path`. On exit 2, report the partial result and missing count. If delivery fails, run `recover` with the original id. If disconnected, read `status ID` or `status` for the latest reserved generation and verify it belongs to this task. Poll with `status --progress ID` while active. Use `status ID` once for verified files. Never repeat an uncertain submission. If a batch has fewer IDs than requested, report the files and ask before accepting a partial row. Stop on Flow security warnings and report the job state.

## Setup and sign-in

If missing, offer the official release for this device and verify its checksum. Use `doctor` for setup, follow `next` and handle paths yourself. Wait for a busy profile. For login_required, open `gflow-rs login` in a local terminal with a TTY. Ask the owner only to sign in or review consent. Never read credentials. The window closes itself. Resume the requested task after successful sign-in if nothing was submitted. Setup alone never authorizes generation.
