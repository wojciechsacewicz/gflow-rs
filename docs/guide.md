# Running jobs

The CLI reads one JSON object from standard input. It writes one JSON result to standard output and exits with a nonzero status on error. Keep the job ID somewhere you can retrieve it after a disconnect.

| Command | What it does |
| --- | --- |
| `capabilities` | Read the local version, accepted inputs, browser mode and pause flag. |
| `plan image` or `plan video` | Validate input locally. The model name can be absent from Flow. |
| `projects` | Open Flow and read visible project IDs. |
| `models image PROJECT` or `models video PROJECT` | Open the project's model menu. |
| `check image` or `check video` | Change settings and read a quote. Skips attachments and submission. |
| `image` or `video` | Submit a job with a fresh UUID in `id`. |
| `status ID` | Read the last saved local state. This doesn't query Google. |

## More commands

| Task | Commands |
| --- | --- |
| [Inspect a project or balance](discovery.md) | `doctor`, `doctor live`, `credits`, `options image PROJECT`, `options video PROJECT`, `project create` |
| [Use existing assets](assets.md) | `upload`, then use media IDs or character names in a job |
| [Work through multiple prompts](batch.md) | `batch plan`, `batch run`, `batch start`, `batch status ID`, `batch cancel ID` |
| [Find and save files](media.md) | `library`, `download`, `recover` |
| [Export at another size](export.md) | `upscale plan`, `upscale options`, `upscale run` |
| [Change a clip](clips.md) | `clip edit` or `clip extend` followed by `plan`, `check` or `run` |
| [Work with local layers](design.md) | `design svg`, `design layers` |

## Request fields

Every plan, check and submission needs a project UUID in `project` and a nonempty `prompt`. Use a new `id` for each intentional submission. The CLI requires a UUID. An omitted `model` uses the default below.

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
| `out` | New filename or existing directory | Same. Multiple results require a directory. |
| `duration` | Omit | 3 to 15 seconds, defaults to 4. Up to 10 seconds with two frames. |
| `max_credits` | Zero | Per-job limit, required to submit |

Image ratios are `1:1`, `16:9`, `9:16`, `4:3`, `3:4`, `8:1`, `1:8`, `4:1`, `1:4`, `21:9`, `3:2`, `2:3`, `5:4` and `4:5`.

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

Use `tools/list` for all 20 tools. Single-word commands keep their names. Pass `mode` to `models`, `options`, `plan` and `check`. Use `project_create` for project creation, `doctor` with `live: true` for online access (add `project` to inspect controls), and `action` for `upscale`, `design`, `batch` and `clip`. The latter also requires `phase`. Use `batch` with `action: "start"` to keep the connection available for cancellation. Login, worker shutdown and clearing a pause stay in the CLI. Only connect trusted agents. A client with access can submit jobs and upload readable local images.

## Credit limits

Images require a readable zero quote. For video, both the process budget `GFLOW_RS_VIDEO_BUDGET` and the job's `max_credits` must be positive. The job limit cannot exceed the process budget. A missing, changing or excessive quote blocks submission. The limit applies per job. It doesn't track cumulative spend.

To change the budget, stop the worker with `gflow-rs stop`, then start the client with the new environment. The worker inherits the environment of the client that started it. Only enable paid work after reviewing the quote.

## Browser and files

macOS and Windows default to headless operation. Linux defaults to a private Xvfb display. Set `GFLOW_RS_BROWSER=headless` to opt into native headless Chrome. There is no automatic browser switch. Chrome sync and extensions are disabled. The project UUID can appear in the browser's process arguments.

A private Rust worker serializes jobs. Chrome closes after each response and before the next browser job. The Linux worker exits after 90 idle seconds. On macOS and Windows each worker exits after one request. Login state and localStorage persist in `~/.local/share/gflow-rs/profile`. The home directory comes from HOME or, when absent, USERPROFILE. Keep that directory private. Results, status reports and any local attachment copies live under `~/.local/share/gflow-rs/ID/`.

## When a job stops

- **Generation paused.** A security challenge or unusual activity response stops submissions across CLI and MCP. Stop automated attempts. The account owner can review the warning, check normal access in Flow, then run `gflow-rs resume` interactively. This clears only the local flag and sends nothing.
- **Unknown result.** Read `gflow-rs status ID` and inspect Flow. Treat `submission_uncertain`, partial results and interrupted downloads as potentially billed. Use [recover](media.md) when the job has recorded its media IDs. Never repeat a prompt to retrieve a file.
- **Refused.** A matching submit response reported unusual activity. This alone doesn't establish billing or an account ban.
- **Slow job.** Diagnostic times are cumulative from worker handling. They exclude queueing and CLI startup. A pre-click timestamp alone doesn't prove Google received a request. Response details identify the operation and status when the client can match them.
