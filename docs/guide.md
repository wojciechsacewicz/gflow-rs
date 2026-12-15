# Running jobs

Use `gflow-rs image "A lighthouse at dusk"` for a single image. Use `gflow-rs plan image "A lighthouse at dusk"` to preview locally. For arbitrary prompts or more settings, pass one JSON object on standard input.

```sh
echo '{"prompt":"Dawn over the bay","model":"nano3","out":"renders/bay.png"}' | gflow-rs image
```

## Follow a job

Add `--no-wait` before the prompt or set `"wait":false` in JSON. Keep the returned job ID. Use the batch ID for cancellation.

1. Poll `gflow-rs status --progress ID` while the worker is active. This reads the saved checkpoint and skips file checks.
2. Run `gflow-rs status ID` for the verified paths. Read `files[].path`. An inactive uncertain job needs inspection in Flow. Never repeat a submission after a lost reply.
3. For identified results with failed delivery, [recover the files](media.md) by job ID. A busy worker returns `job_active`. Keep any files returned with `status_write_failed`.

The CLI writes one JSON result. Exit 2 means partial delivery. Exit 1 signals a failure, including a failed receipt write. Reading a saved partial result with status succeeds. Credits are quotes. Only the provider can confirm billing.

## Choose an input

Use a positional prompt or send JSON on stdin. Image prompts and offline plans accept idle agent pipes. For video generation, send the entire job as JSON or close stdin for a positional prompt. This protects budgets from slow pipes. Use JSON for prompts starting with a dash.

## Commands

| Command | What it does |
| --- | --- |
| `capabilities` | Read the local version, accepted inputs and browser mode. |
| `plan image` or `plan video` | Validate input locally. The model name can be absent from Flow. |
| `projects` | Open Flow and read visible project IDs. |
| `models image PROJECT` or `models video PROJECT` | Open the project's model menu. |
| `check image` or `check video` | Change settings and read a quote. Skips attachments and submission. |
| `image` or `video` | Submit once and return the job ID. |
| `status --progress ID` | Poll state without reading media bytes or returning files. Use regular status once for verified delivery. |
| `status [ID]` | Read the saved job state. Without an ID this shows the latest reserved generation across clients. This doesn't query Google. |

## More commands

| Task | Commands |
| --- | --- |
| [Inspect a project or balance](discovery.md) | `doctor`, `doctor live`, `credits`, `options image PROJECT`, `options video PROJECT`, `project create` |
| [Use existing assets](assets.md) | `upload`, then use media IDs or character names in a job |
| [Work through multiple prompts](batch.md) | `batch plan`, `batch run`, `batch start`, `batch status ID`, `batch cancel ID`, `batch accept-partial ID` |
| [Find and save files](media.md) | `library`, `download`, `recover` |
| [Export at another size](export.md) | `upscale plan`, `upscale options`, `upscale run` |
| [Change a clip](clips.md) | `clip edit` or `clip extend` followed by `plan`, `check` or `run` |
| [Work with local layers](design.md) | `design svg`, `design layers` |
| [Manage session, cleanup and updates](setup.md#maintenance) | `login`, `logout`, `open [PROJECT]`, `clean [--older-than DAYS] [--yes]`, `update [--check]`, `uninstall [--keep-media] [--yes]` |

## Request fields

Only `prompt` is required for images. The CLI assigns a UUID unless you provide `id`. Use an explicit ID for concurrent work where you need to recover from a disconnect. Models accept Flow menu labels and the aliases `nano3`, `nano-3`, `omni` and `omni-flash`.

Project selection uses `project`, then `GFLOW_RS_PROJECT`, then the last project used for a completed generation or created by this installation. Upgrades look for the newest completed job or project receipt. With no previous project or an explicit missing-project message from Flow, submission creates one. Pinned projects and project-bound references never silently switch to a new project. A network failure, ambiguous creation or sign-in page stops the operation. Use `projects` and specify a project to resolve an uncertain creation. Neither `plan` nor `check` creates a project.

| Field | Image | Video |
| --- | --- | --- |
| `model` | Nano Banana 3 | Omni 1.2 Flash |
| `aspect` | Defaults to `1:1`. See list below. | `16:9` (default) or `9:16` |
| `resolution` | `1K`, `2K` | `360p`, `720p` |
| `thinking` | `low`, `medium`, `high` | Omit |
| `count` | 1 to 4, defaults to 1 | 1 to 4, defaults to 1 |
| `refs` | Up to 14 local files | Up to 7 local files |
| `frames` | Omit | Start, or start and end. Omit `refs` when using frames. |
| `ref_ids`, `characters` | Project image IDs and saved names count toward 14 | Count toward 7. Omit when using frames. |
| `frame_ids` | Omit | Project image IDs in place of local frames |
| `out` | New filename or directory | Same. Multiple results require a directory. |
| `duration` | Omit | 3 to 15 seconds, defaults to 4. Up to 10 seconds with two frames. |
| `max_credits` | Zero | Per-job limit or configured default |

Image ratios are `1:1`, `16:9`, `9:16`, `4:3`, `3:4`, `8:1`, `1:8`, `4:1`, `1:4`, `21:9`, `3:2`, `2:3`, `5:4` and `4:5`.

Use `out_dir` for directories including dotted names, or `out_file` for a single filename with extension. Specify only one destination. Plans accept the submission JSON including `wait`, decode references locally and report `project_source`, `missing_requirements` and `requires_live_check`. A plan is validated when local requirements are met. Availability and the quote still require a live check.

The table describes local validation. Flow may offer fewer options. Omitted resolution and thinking use the current selection. The CLI selects native resolution and saves the original bytes. It never upscales a result to match your request.

Use arrays of local PNG, JPEG or WebP paths for references and frames, up to 32 MiB each. Attachments are uploaded during a real job and can remain in the project after a failure. Review any upload terms in Flow yourself.

Prompts may contain line breaks. The client normalizes line endings and trims surrounding whitespace. It checks the text and attachment count again before clicking Generate. If the editor changes the content, the job stops before submission.

## MCP

For clients that use an `mcpServers` configuration, add this entry. The client must be able to find the executable on its PATH.

```json
{
  "mcpServers": {
    "gflow": { "command": "gflow-rs", "args": ["mcp"] }
  }
}
```

Use `tools/list` for all 20 tools. Single-word commands keep their names. Pass `mode` to `models`, `options`, `plan` and `check`. Use `project_create` for project creation, `doctor` with `live: true` for online access (add `project` to inspect controls), and `action` for `upscale`, `design`, `batch` and `clip`. The latter also requires `phase`. Use `batch` with `action: "start"` to keep the connection available for cancellation. Login and worker shutdown stay in the CLI. Only connect trusted agents. A client with access can submit jobs and upload readable local images.

## Credit limits

Images require a readable zero quote. A video needs one approved positive limit, either `max_credits` or `GFLOW_RS_VIDEO_BUDGET`. If configured, the environment value also sets a ceiling, including zero. Without a limit, planning returns `next: set_max_credits` and submission stops before opening Chrome. A missing, changing or excessive quote blocks submission. Separate jobs do not share a cumulative balance.

## Browser and files

macOS and Windows default to headless operation. Linux defaults to a private Xvfb display. Set `GFLOW_RS_BROWSER=headless` to opt into native headless Chrome. There is no automatic browser switch. The project UUID can appear in the browser's process arguments.

A private Rust worker serializes jobs. Chrome closes after each response and before the next browser job. The Linux worker exits after 90 idle seconds. On macOS and Windows each worker exits after one request. Login state and localStorage persist in `~/.local/share/gflow-rs/profile`. The home directory comes from HOME or, when absent, USERPROFILE. Keep that directory private. Results, status reports and any local attachment copies live under `~/.local/share/gflow-rs/ID/`.

## When a job stops

- **Flow security warning.** The current operation stops with `flow_security_warning` and `retry: false`. Check the job status and any challenge in Flow. There is no local lock to clear. Never resubmit an uncertain job.
- **Status write failed.** When `status_write_failed` is true, keep the returned result and file paths. The local status may be stale. Do not resubmit.
- **Unknown result.** Read `gflow-rs status ID` and inspect Flow. If you see `worker_response_lost`, follow the returned status command and do not resubmit. Treat `submission_uncertain`, partial results and interrupted downloads as potentially billed. Use [recover](media.md) when the job has recorded its media IDs. Never repeat a prompt to retrieve a file.
- **Refused.** Flow reported unusual activity, a daily limit or denied model access. Check the code and diagnostics. This alone doesn't establish billing or an account ban.
- **Slow job.** Diagnostic times are cumulative from worker handling. They exclude queueing and CLI startup. A pre-click timestamp alone doesn't prove Google received a request. Response details identify the operation and status when the client can match them.
