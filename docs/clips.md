# Edit or extend a Flow clip

Use `clip edit` to change an existing generated video with Omni 1.2 Flash. Use `clip extend` to continue it by one segment. Both preserve the source aspect ratio. They need a completed generated clip in the specified project. Uploaded files, additional references, seeds and multi-segment chains are outside these commands.

## Start offline

```sh
gflow-rs clip extend plan <<'JSON'
{
  "project": "11111111-1111-4111-8111-111111111111",
  "media_id": "22222222-2222-4222-8222-222222222222",
  "prompt": "Continue the slow camera pan across the valley.",
  "duration": 4
}
JSON
```

Replace the placeholder IDs with your project and source media UUIDs before opening Flow. Extension duration defaults to 4 seconds and accepts 3 to 10 seconds when the account offers them. Omit `duration` for edits.

| Phase | Behavior |
| --- | --- |
| `plan` | Check local fields without opening Chrome. |
| `check` | Open the source in Flow, verify the current version and read a stable quote without inserting a prompt or submitting. |
| `run` | Insert the prompt and check the actual quote again before submitting. Requires a fresh `id` and a positive `max_credits` no greater than the process budget `GFLOW_RS_VIDEO_BUDGET`. |

For MCP, call `clip` with the same fields, plus `action` (`edit` or `extend`) and `phase` (`plan`, `check` or `run`).

A missing or changing price blocks a run. Some editor layouts may omit a readable price. The client checks the target workflow before allowing one matching submission. The editor must have no existing draft. An extension may reuse its source media ID. The new workflow ID identifies the result.

After an interruption, inspect `gflow-rs status ID`. A status of `remote_started` or `download_pending` means the media ID was recorded. Try recovery before considering another job. An uncertain submission may already have incurred a charge.

Offline checks cover request validation, credit gating, the single-submit guard, and matching results across versions. Live clip editing, pricing and delivery remain unverified.
