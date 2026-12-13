# Set up gflow-rs for an agent

Use a regular Linux user. If an installation already exists, first check for active jobs and let them finish. Keep the existing private data directory and any security pause intact. Stop an idle worker with `gflow-rs stop` before upgrading.

## Install and test offline

Use recent stable Rust and Cargo. From the repository root, run these commands with the Cargo bin directory on PATH.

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

Expect version 0.5.0 and a plan with `"submitted":false`. This example uses a placeholder project. The installed binary runs without Node or Python.

For browser operations check `doctor` for executable Google Chrome at `/opt/google/chrome/chrome`, curl, Xvfb, xauth and xvfb-run. Video delivery needs FFmpeg's ffprobe. Use the owner's approved software sources. Windowed Chrome on a virtual display is the default. Set `GFLOW_RS_BROWSER=headless` for native headless mode. Both start fresh processes and keep the same private profile. Leave paid operations disabled unless the owner sets a budget.

## Connect

Configure [stdio MCP](guide.md#mcp) using the installed executable. Test with `capabilities` and `plan`. Only grant access to trusted clients. An agent with these tools can read local images, upload them, write output files and submit work.

If the owner wants online access, have them run `gflow-rs login` on a private graphical display, sign into Flow, open a project and close Chrome. Skip login when a working profile already exists. Never copy browser credentials, accept terms for someone else or clear a pause. A paused installation is ready for local work only.

Once online access is approved, `gflow-rs doctor live` and `gflow-rs projects` can verify access. Discover [models and options](discovery.md) before choosing settings. Stop after setup. Submitting a test prompt requires separate authorization.
