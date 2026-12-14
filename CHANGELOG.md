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
