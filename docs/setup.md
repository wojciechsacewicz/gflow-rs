# Set up gflow-rs for an agent

Run as a regular user on Linux, macOS or Windows. If an installation already exists, first check for active jobs and let them finish. Keep the existing private data directory intact. Stop an idle worker with `gflow-rs stop` before upgrading.

## Install and test offline

Download the [release](https://github.com/wojciechsacewicz/gflow-rs/releases/latest) for your OS and CPU. Verify its SHA-256 checksum, extract the archive and place `gflow-rs` (`gflow-rs.exe` on Windows) on PATH. The binaries are unsigned by a publisher. If your device requires a trusted signature, build locally with stable Rust and Cargo.

To build from source, run the first command in the repository root. For a prebuilt binary, start at the version check. The example uses a POSIX shell.

```sh
cargo install --locked --path .
gflow-rs --version
gflow-rs doctor
gflow-rs plan image "A tiny lighthouse at dusk"
```

Expect version 0.6.51 and a plan with `"submitted":false`. Planning never creates a Flow project. The installed binary runs without Node or Python.

## Browser setup

| System | Default | Browser discovery |
| --- | --- | --- |
| macOS | Headless | Chrome, Chromium, Helium, Edge or Brave in Applications |
| Windows | Headless | Chrome, Edge or Chromium in Program Files or local app data |
| Linux | Private Xvfb display | Chrome or Chromium in standard system locations |

Use `GFLOW_RS_CHROME` for an absolute path to a trusted browser executable. On macOS choose the executable inside the app bundle. Use `GFLOW_RS_BROWSER=headless` on Linux without Xvfb, or `headed` to show the browser on a desktop. Linux headed mode needs Xvfb, xauth and xvfb-run. Run `doctor` to check the local browser, curl and ffprobe. Video delivery requires ffprobe. Leave paid operations disabled unless the owner sets a budget.

## Keep Chrome stable

Set `GFLOW_RS_CHROME` before the first local `doctor` or browser launch. Prefer a trusted, versioned Chrome for Testing installation that stays in place. The first successful version check with the profile lock saves the resolved executable path and full four-part version in private `browser.json` beside the profile. After that you can unset the variable. Login, interactive windows, CLI and MCP jobs use the same pin. A conflicting override, missing executable or in-place update blocks launch. Check `chrome_version` or `chrome_error` in `doctor`. The pin does not disable OS updates or guarantee a signed-in session.

To adopt a newer build or move the same version, finish active jobs, run `gflow-rs stop`, close interactive windows and set `GFLOW_RS_CHROME` to the new executable. Run `gflow-rs browser pin VERSION` with its exact four-part version, then `gflow-rs doctor`. Keep the browser patched. Approval is CLI-only. Even explicit approval cannot go below the pin or the profile’s recorded `Last Version`. Without either record the first check establishes the baseline. Logout removes the session and keeps the browser choice.

## Sign in

For T3 Code, put the executable on PATH and install the [agent skill](../.agents/skills/gflow-rs/SKILL.md). No server configuration is necessary.

Use the `next` field from `doctor` to guide the owner one step at a time. If online access is requested and sign-in is needed, offer to launch `gflow-rs login` with a terminal on their desktop. The owner signs into Google and handles any consent. The dedicated window closes once the project list or editor is ready. Closing it manually also triggers a saved-session check. Wait for `signed_in: true`. Skip login when a working profile already exists. Never copy browser credentials or accept terms for someone else. Refresh the installed skill after upgrading.

Once online access is approved, `gflow-rs doctor live` and `gflow-rs projects` can verify access. Discover [models and options](discovery.md) before choosing settings. Stop after setup. Submitting a test prompt requires separate authorization.

## Maintenance

- `gflow-rs open [PROJECT]` opens your Flow profile in Chrome for manual inspection or account checks.
- `gflow-rs logout` clears the saved browser profile while keeping downloaded media and job receipts.
- `gflow-rs clean [--older-than DAYS]` previews cleanup of completed/terminal job folders (add `--yes` in an interactive terminal to delete; active and uncertain jobs are always preserved).
- `gflow-rs update [--check]` checks GitHub Releases and replaces the binary after verifying its SHA-256 checksum.
- `gflow-rs uninstall [--keep-media]` previews removal of local data and the executable (add `--yes` in an interactive terminal to confirm).
