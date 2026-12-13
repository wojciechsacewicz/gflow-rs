# Unreleased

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
