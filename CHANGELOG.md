# 0.6.51

- Wait for closing settings submenus and secondary `.cdk-overlay-backdrop` overlays (and unoccluded radio targets) before clicking `count` or other settings controls, fixing `control unavailable` when changing `aspect` and `count` in the same job.
- Wait for a newly uploaded reference asset's `/asb/` thumbnail URL in the ingredients picker before committing, fixing `wrong reference thumbnail` on inline `refs` jobs.

# 0.6.5

- Adapt Flow automation to Google Flow's updated layout:
  - Dismiss `.glue-cookie-notification-bar` before every interactive operation (preferring reject when offered), instead of only in `focus`.
  - Detect and skip Flow walkthrough overlays (`flow-home-walkthrough-card`, `flow-agent-centric-walkthrough`, `.walkthrough-dialog`) across home and project operations while continuing to fail closed on legal/privacy consent (`app-onboarding-dialog`), upload consent (`flow-upload-consent-dialog`), and unknown dialogs.
  - Detect Flow Agent mode (`flow-agent-mode-switch`, `flow-agent-mode-toggle-chip`, `flow-creative-agent-prompt-box`) and switch back to the normal direct-generation composer before reading settings or submitting.
  - Wait for `<flow-loading-page>` to clear during page readiness and interactive steps, wait for stable button/menu geometry before clicking animated triggers (`settings`, `upload`, model and aspect menus), and close settings via `.cdk-overlay-backdrop` when Flow's `settings-menu-backdrop` covers the trigger button.
  - Update `export/menu.js` for `/project/{project}/edit/{uuid}` detail routes, sibling tile hit targets, and repeated resolution labels such as `2K Original size (2K)`.
  - Check control reachability in `doctor live --deep` and add sanitized `block` diagnostics (reason, element tags, and allowlisted structural classes only).
- Verified with `./scripts/check --worktree`, all 18 isolated loopback Chrome tests, and live signed-in runs covering `doctor live`, `doctor live --deep`, `projects`, `credits`, `library`, `models`/`options` (image and video), `check image`, live walkthrough skip, live Flow Agent exit, `upload`, 0-credit `image` (prompt-only and `ref_ids`), `status`, `recover`, `download`, `upscale options`, and live MCP stdio tools. Paid or mutating flows (`video`, `clip edit`/`extend`, `upscale run`, `project create`) remain verified offline/in fixtures only.

# 0.6.4

- Harden Flow UI automation across all 7 browser scripts (`ready.js`, `discovery/page.js`, `flow.js`, `assets/picker.js`, `clips/editor.js`, `export/menu.js`, plus `login.rs`) with zero-overhead semantic selector ladders (exact Angular tag -> ARIA role / Material icon / URL fallback) while preserving strict fail-closed single-match guards.
- Fix `.google-symbols` icon matching inconsistency in `clips/editor.js` and generalize media tile (`[data-media-id]`), settings popover, duration slider, aspect trigger, and project title fallbacks so future Flow component renames degrade gracefully.
- Attach sanitized structural DOM diagnostics (`tags`, `icons`, `roles` only, never prompts or titles) to Flow UI stop errors and incomplete `doctor live --deep` reports so any future Google Flow redesign can be diagnosed immediately.

# 0.6.3

- Support Google Flow's redesigned home page (`<flow-home-page>` and `<flow-projects-grid>`): `login`, `doctor live`, `projects` and `project create` now detect the new home layout and switch to the `grid_view` projects tab before locating the project list or New project button.
- Add owner-only lifecycle CLI commands (not exposed over MCP):
  - `gflow-rs logout` to stop any worker and clear the saved browser profile without deleting job receipts or media.
  - `gflow-rs open [PROJECT]` to launch your Flow profile in a normal interactive Chrome window without remote debugging.
  - `gflow-rs clean [--older-than DAYS] [--yes]` to preview or delete completed/terminal job folders while preserving the browser profile, batches, active jobs and uncertain receipts.
  - `gflow-rs update [--check]` to check GitHub Releases and self-update with SHA-256 verification.
  - `gflow-rs uninstall [--keep-media] [--yes]` to preview or remove local data and the executable while refusing to run during active work.

# 0.6.2

- Stop advertising Chrome as automation-controlled (`navigator.webdriver` is now `false` natively in both headed and headless launches, including `gflow-rs login`). Open normal browser windows instead of `--app=` standalone mode and align headless screen metrics with the window size.
- Drive Flow settings, composer focus, upload menu and clip submission with trusted CDP mouse events (`mouseMoved`, `mousePressed`, `mouseReleased` with randomized jitter) and keyboard slider steps instead of synthetic DOM `element.click()`.
- Skip the redundant second settings-panel reopen on prompt-only jobs without attachments, add 0.5-1.5 s randomized pacing between consecutive batch rows, and require visible reCAPTCHA `bframe` dimensions before reporting a security challenge.
- Verified with `./scripts/check --full`, offline Chrome 159 fingerprint checks, and `scripts/bench.py --guard`; signed-in Flow generation needs live verification on a freshly signed-in profile.

# 0.6.1

- Deliver image results in the same run. Images now download through the signed-in browser, as `recover` already did. In 0.6.0, every image job ended in `delivery_failed` until you ran `recover`.
- `batch status` now says how to continue a stopped batch: `next` is `resume_batch`. Rerun `batch run` with the same batch ID and jobs.

# 0.6.0 · Quiet runs, reliable results

**Start a job, get back to work, and pick up the verified files when they're ready.** This release brings the improvements developed since 0.5.5 into one upgrade. The command line works on its own. No always-on server or MCP configuration is required.

[Quick start](https://github.com/wojciechsacewicz/gflow-rs#setup) · [Running jobs](https://github.com/wojciechsacewicz/gflow-rs/blob/main/docs/guide.md) · [Recovery](https://github.com/wojciechsacewicz/gflow-rs/blob/main/docs/media.md) · [Measurements](https://github.com/wojciechsacewicz/gflow-rs/blob/main/docs/benchmarks/0.6.0.md)

## ✨ A shorter path from a prompt to a file

```sh
gflow-rs image --no-wait "A floating greenhouse at sunrise"
```

Save the returned ID. While the job runs, read the small progress response. When it finishes, request verified paths once.

```sh
gflow-rs status --progress "$JOB_ID"
gflow-rs status "$JOB_ID"
```

- **Stay in your editor.** Normal desktop runs use headless Chrome by default. Login stays interactive. Linux still supports a private Xvfb display.
- **Follow one ID.** A background job keeps the same job ID while queued, during submission and after delivery. Use the batch ID to cancel remaining work.
- **Know when to wait.** Activity comes from worker locks. An uncertain submission with an active worker can still be processing. An inactive one needs inspection.
- **Use your last project.** A successful generation updates the saved project. A fresh standalone job can create one if the previous project is confirmed missing. Bound characters and media stay tied to their project.
- **Keep prompts literal.** Help flags open help. Dash-prefixed prompts work through JSON. Offline plans and positional image prompts tolerate idle agent pipes.

## ⚡ Where the time went

We replayed five real Nano Banana 3 JPEGs through three release-mode binaries. Across 35 local recoveries per build, the median fell from **66.58 ms in 0.5.5 to 24.30 ms in 0.6.0**. Every published copy matched the source bytes.

Several operations are new since 0.5.5. For those, the baseline is the **unreleased development build before tuning**. The following figures come from one Apple Silicon Mac.

| Local workload | Before tuning | 0.6.0 | Change |
| --- | ---: | ---: | ---: |
| Poll the next row after four interrupted 4K outputs | 408.69 ms | 4.54 ms | **90× faster** |
| Fully verify the same batch | 406.19 ms | 91.08 ms | **4.5× faster** |
| Reserve a queue of 500 jobs | 2.20 s | 343 ms | **6.4× faster** |
| Recover to an existing 4K file | 139.11 ms | 41.44 ms | **3.4× faster** |
| Peak memory during that recovery | 30.22 MiB | 3.06 MiB | **90% less** |
| CPU time for the four-output progress check | 404.51 ms | 3.22 ms | **99.2% less** |
| Allocated ownership data for 500 waiting IDs | 2,048,512 B | 4,608 B | **99.78% less** |

The fast poll reads the saved checkpoint. Full status checks the files and can reconcile an interrupted receipt. On a loopback Chrome fixture, 19 grid reads sent **92.8% fewer request bytes** through the local browser pipe. Internet traffic and provider generation time are separate costs.

### Under the hood

- Install the grid reader once and wake on browser replies, with a timed fallback for UI changes. Skip old image URLs and avoid collecting unnecessary tiles while results are pending.
- Use accelerated SHA-256 where supported. Stream large files through bounded buffers. Reuse verified dimensions when the bytes match the stored digest.
- Clone files on compatible macOS volumes so editing the output leaves the private original intact. Other filesystems can use the copy path.
- Share immutable queue ownership data across waiting IDs. Keep an individual claim for each job that starts.
- Reuse an uploaded reference only when its content digest and the current project's visible media agree. Recheck local bytes before upload.
- Return only the requested row in a job lookup. Keep media and full receipts out of progress responses.

## 🧭 Catch problems before opening Flow

- Local plans report requirements, project selection and the need for live checks. Inspect the possible output names before starting a large job.
- Reject duplicate JSON keys, including nested batch fields, before they can change a budget. A malformed credit value no longer gets echoed into the diagnostic.
- Reject known model and mode mismatches, occupied IDs, invalid references, contradictory project IDs and conflicting destinations.
- Use `out_file` or `out_dir` for explicit intent, including directory names with dots. Image planning considers different output extensions, file-versus-directory collisions and platform filename rules.
- Detect missing download tools before submitting. Resuming a queue checks the requirements of remaining jobs.
- Keep video budgets in one JSON request. Positional video generation requires a terminal or closed input so a late budget cannot be lost.
- Check settings and price again before submission. Generation, clip editing and export share credit parsing. Unknown and ambiguous charges stop the operation. Images still require a zero-credit quote.
- Surface a security warning above a partial result or delivery error. Inspect the affected operation before continuing. Unrelated queues stay independent.

## 🧰 Recovery without another generation

```sh
printf '{"id":"%s","out_dir":"renders"}\\n' "$JOB_ID" | gflow-rs recover
```

| What happened | What to do |
| --- | --- |
| The client disconnected | Inspect the returned job ID. Use `status` for the latest reserved generation if needed. |
| A worker is still writing files | Wait for the lock to clear. Recovery returns `job_active`. |
| Flow identified more results than arrived | Recover the known IDs before deciding whether anything is missing. |
| A delivered file moved or changed | Read the verified fallback path and the original destination from full status. |
| A private copy is damaged | Recovery checks known external copies first. If prompted, use `repair:true` to re-download and compare the recorded digest. |
| The result arrived but the receipt write failed | Keep the returned files. Inspect `status_write_failed` and recover the same job. |
| The original submission record is gone | Recovered files remain usable. Submission stays unknown and the queue stays stopped. |

**Two records tell the story.** The original generation receipt retains the quote and diagnostic evidence. The latest verified delivery records where the files went. A recovery that uses the cache can retain an earlier external path for later repair.

- Check the project, media identity, workflow version, mode and expected result count before advancing a queue. Check known hashes on both download and recovery.
- Preserve confirmed IDs before reporting a later Flow error. Return every available verified local file even if an earlier result is damaged. Preserve the repair instructions and give security warnings priority.
- Keep usable library entries visible when a different catalog is damaged. Look for `damaged_jobs` in the response.
- Repeating a copy to an identical file succeeds. A different file is left untouched. Publication syncs the destination directory on supported systems.
- If the final generation receipt cannot be saved, a background job attempts a second write under its batch. Both status commands can expose that report. A failure of both storage locations can still leave the outcome uncertain.

## 🧵 Batches that survive interruptions

- Pin the default project and the SHA-256 of local references. A changed input stops a resume before it can silently change the request.
- Set `per_video_credits` as a row default. Individual limits still have to fit the batch total and any configured environment cap.
- Reserve waiting IDs before acknowledging startup. A conflicting historical ID names its owners. When a batch is cancelled, IDs of untouched rows can be reused.
- Preserve a completed, partial or refused row when later work is cancelled. Recovery alone never starts another row.
- Distinguish a failed launch, a lost worker response and an uncertain submission. Retain the identifiers needed to investigate without generating again.
- For a genuinely short result, review the files and use `gflow-rs batch accept-partial "$BATCH_ID"`. Accepted rows stay marked `partial_accepted`. Resume separately with the same manifest.
- If another batch has corrupt metadata, status and cancellation remain available. Restore the damaged manifest before making reservations that cannot be checked safely.

## 🔌 CLI and integration changes

| Signal | Meaning |
| --- | --- |
| Exit `0` | Success, including reading an existing partial status |
| Exit `1` | Failure, including a failed receipt write even when files are present |
| Exit `2` | Partial delivery. Read `requested`, `delivered`, `missing` and `files` |
| `retry:false` | Do not automatically repeat the operation |

The optional stdio interface accepts the same recovery controls and reports partial delivery and receipt failures as tool errors. Input size is bounded. The bundled agent guide now shows how to poll, handle a disconnect and hand off verified files.

## 📦 Upgrading from 0.5.5

1. Let active jobs finish and stop an idle worker with `gflow-rs stop`. Close old stdio clients before switching binaries.
2. Keep the existing private data directory. Replace the executable for your platform and check `gflow-rs --version`.
3. Run `gflow-rs doctor` and inspect existing batches before resuming. Keep the original manifest, working directory and reference files.

> **Checkpoint compatibility**
> This version reads older checkpoints. Once rewritten, new checkpoints require 0.6.0 or later. Finish active queues before downgrading. Older jobs may lack hashes or a reference snapshot.

## 🧪 What we tested

Five single-image Nano Banana 3 generations exercised five aspect ratios, 1K and 2K, three thinking levels and a background run. Each matched one submission to one downloaded result. Flow quoted zero credits. Video generation and paid export were outside the live run.

The regression suite covers interrupted writes, stale cache entries, partial recovery, duplicate budgets, cancellation, local browser events and output conflicts. The new offline performance guard checks polling cost, recovery memory and ownership storage on macOS CI.

# 0.5.5

- Generate from a quoted prompt. Reuse the last project, including prior local receipts. Create a new project only when needed.
- Assign job and batch IDs, support background generation, and read the latest generation with `status`.
- Accept model aliases, create output folders and infer projects for catalogued downloads and recovery.
- Accept one approved video budget. A configured environment budget remains a ceiling.
- Use the local CLI directly in the agent skill. Existing stdio integrations remain available.

# 0.5.4

- Remove the persistent generation lock, `resume` command and `generation_paused` flag. Older lock files are ignored.
- Report `flow_security_warning` on the affected operation. Preserve job receipts, credit limits and duplicate protection. Never retry automatically.
- Read older paused batches as ready without starting them. Refresh the agent skill and restart long-lived MCP connections on upgrade.

# 0.5.3

- Guide first use with a suggested next step. Login checks existing access, closes its own browser when Flow is ready and verifies the saved session.
- Run the same CLI and stdio MCP server on macOS, Windows and Linux. Desktop workers exit after each request.
- Discover local Chromium browsers or set an absolute executable path with `GFLOW_RS_CHROME`. Desktop jobs default to headless operation.
- Use native pipes for browser communication and background batches. Keep the dedicated profile and the existing Linux data layout.
- Build and verify native release archives for each platform.

# 0.5.2

- Select the media menu even when collections and tools have their own add buttons. Match upload replies to the project and check the unique upload name when metadata lacks an ID.
- Attach images through the ingredient picker. Check thumbnails alongside character mentions before submission. Recheck the highlighted asset without a fixed 3.5 second wait.
- Save images with their verified extension and return the actual path. Existing files stay untouched.
- Report `delivery_failed` separately from uncertain submission. Recover by job ID without regenerating. Batches stop on the failed row.
- Keep completed image and video replies short. Full diagnostics remain available through `status`.
- Inspect project controls without editing a draft using `doctor live --deep PROJECT` or MCP `doctor` with `live` and `project`.

# 0.5.1

- Fixed false draft mismatches when Chrome represents line breaks as paragraphs or empty blocks. A changed prompt or attachment still stops submission.
- Fixed premature browser timeouts when a response arrived in fragments across two polling intervals.
- Fixed original image downloads from Flow-hosted thumbnails. A visible image with an unsupported source now reports a different error from an absent tile.
- Fixed video jobs that waited for a download link even when the editor already had the result. The CLI and MCP now check the recorded clip version without submitting another job.

# 0.5.0

- Discover model options, inspect credits, diagnose the local setup and create a named project.
- Supply local files, saved image IDs or named characters. Upload an image for later reuse.
- Plan or start a serial batch with a total cap. Inspect progress and cancel remaining requests.
- Save outputs to a chosen destination, browse local media and recover recorded files without resubmitting.
- Inspect export sizes, request an upscale and edit or extend an existing clip.
- Compose local PNG layers into an SVG and extract embedded PNGs.
- Use the same operations through 20 stdio MCP tools. Owner-only commands stay in the terminal.
- Reject changed drafts and mismatched media. Keep a durable pause after a security warning.

**Experimental.** Local CLI, MCP, media and isolated Chrome tests cover this version. Signed-in Flow paths still need live verification. Existing local reports stay readable. The media index starts with new 0.5.0 receipts.

See the [guide](docs/guide.md) and [benchmark data](docs/benchmarks/README.md).
