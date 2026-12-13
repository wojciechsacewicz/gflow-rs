# gflow-rs

- See docs/setup.md for installation, docs/guide.md for commands and docs/development.md for tests.
- Run ./scripts/check --worktree to check changes. Use ./scripts/check --full before a release.
- Keep CLI and MCP behavior consistent. Validate input and credit limits before opening the browser. Preserve job receipts across interruptions.
- Use disposable profiles in tests. Never use a real account during automated checks or retry an uncertain submission. Stop the current operation on a Flow security warning.
- Keep credentials, account identifiers, browser data, generated media and local paths out of commits, test fixtures and release archives.
