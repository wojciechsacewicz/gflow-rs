# Set up gflow-rs for an agent

Run as a regular user on Linux, macOS or Windows. If an installation already exists, first check for active jobs and let them finish. Keep the existing private data directory and any security pause intact. Stop an idle worker with `gflow-rs stop` before upgrading.

## Install and test offline

Download the [release](https://github.com/wojciechsacewicz/gflow-rs/releases/latest) for your OS and CPU. Verify its SHA-256 checksum, extract the archive and place `gflow-rs` (`gflow-rs.exe` on Windows) on PATH. The binaries are unsigned by a publisher. If your device requires a trusted signature, build locally with stable Rust and Cargo.

To build from source, run the first command in the repository root. For a prebuilt binary, start at the version check. The example uses a POSIX shell.

```sh
cargo install --locked --path .
gflow-rs --version
gflow-rs doctor
gflow-rs plan image <<'JSON'
{
  "project": "11111111-1111-4111-8111-111111111111",
  "prompt": "A tiny lighthouse on a stack of books at dusk",
  "aspect": "16:9",
  "resolution": "2K",
  "thinking": "low"
}
JSON
```

In PowerShell, use this offline plan in place of the heredoc.

```powershell
'{"project":"11111111-1111-4111-8111-111111111111","prompt":"A tiny lighthouse at dusk"}' | gflow-rs plan image
```

Expect version 0.5.3 and a plan with `"submitted":false`. This example uses a placeholder project. The installed binary runs without Node or Python.

## Browser setup

| System | Default | Browser discovery |
| --- | --- | --- |
| macOS | Headless | Chrome, Chromium, Helium, Edge or Brave in Applications |
| Windows | Headless | Chrome, Edge or Chromium in Program Files or local app data |
| Linux | Private Xvfb display | Chrome or Chromium in standard system locations |

Use `GFLOW_RS_CHROME` for an absolute path to a trusted browser executable. On macOS choose the executable inside the app bundle. Use `GFLOW_RS_BROWSER=headless` on Linux without Xvfb, or `headed` to show the browser on a desktop. Linux headed mode needs Xvfb, xauth and xvfb-run. Run `doctor` to check the local browser, curl and ffprobe. Video delivery requires ffprobe. Leave paid operations disabled unless the owner sets a budget.

## Connect

In T3 Code, add a local MCP server with the absolute binary path as its command and `mcp` as its only argument. Restart existing MCP connections after upgrading. Configure [stdio MCP](guide.md#mcp) using the installed executable. Test with `capabilities` and `plan`. Only grant access to trusted clients. An agent with these tools can read local images, upload them, write output files and submit work.

Use the `next` field from `doctor` to guide the owner one step at a time. If online access is requested and sign-in is needed, offer to launch `gflow-rs login` with a terminal on their desktop. The owner signs into Google and handles any consent. The dedicated window closes once the project list or editor is ready. Closing it manually also triggers a saved-session check. Wait for `signed_in: true`. Skip login when a working profile already exists. Never copy browser credentials, accept terms for someone else or clear a pause. A paused installation is ready for local work only.

Once online access is approved, `gflow-rs doctor live` and `gflow-rs projects` can verify access. Discover [models and options](discovery.md) before choosing settings. Stop after setup. Submitting a test prompt requires separate authorization.
