# Serial batches

One row is one image or video job. A row’s `count` controls variants of its own prompt. Use a batch when several prompts should run in order.

## Plan first

Save this example as `batch.json`. Omit example IDs to generate them automatically. To resume, reuse the returned batch ID with the original jobs. Omitted row IDs are derived from batch ID and position.

```json
{
  "id": "11111111-1111-4111-8111-111111111111",
  "max_credits": 0,
  "jobs": [
    {
      "id": "22222222-2222-4222-8222-222222222222",
      "project": "44444444-4444-4444-8444-444444444444",
      "mode": "image",
      "prompt": "A tiny lighthouse on a stack of books at sunrise"
    },
    {
      "id": "33333333-3333-4333-8333-333333333333",
      "project": "44444444-4444-4444-8444-444444444444",
      "mode": "image",
      "prompt": "A tiny lighthouse on a stack of books at sunset"
    }
  ]
}
```

`gflow-rs batch plan < batch.json` validates every row offline. No browser opens. Use the same [request fields](guide.md) as a single generation, plus `mode` and a unique row `id`. Don't reuse a destination filename across rows.

Use `per_video_credits` to set the default for video rows. For example, two videos with `per_video_credits: 5` reserve 10 in total. Individual row limits override that default. Without either, each video inherits the configured environment ceiling. With multiple videos, set explicit row limits or a shared per-video limit so the sum fits the ceiling. The CLI never divides an approved budget implicitly. Batch `max_credits` defaults to the sum of all row limits and cannot be lower. This sum appears as `reserved_credits` and doesn't indicate actual billing. Each video needs a positive row limit, and a configured environment ceiling applies to their sum. Images require a zero quote. Always check individual quotes before committing to paid work.

## Run or start

Choose one command. Both can generate real media.

| Command | Behavior |
| --- | --- |
| `gflow-rs batch run < batch.json` | Wait for the batch to finish or stop. |
| `gflow-rs batch start < batch.json` | Launch a background process and return after it records the queue. |
| `gflow-rs batch status BATCH_ID` | Read progress and whether a runner still holds the lease. |
| `gflow-rs batch accept-partial BATCH_ID` | Accept the current partial result after reviewing its files. The row stays marked partial_accepted. Resume separately. |
| `gflow-rs batch cancel BATCH_ID` | Stop the remaining rows. A row past its submission checkpoint can still complete and incur charges. |
| `gflow-rs status JOB_ID` | Read a particular row’s result, files and diagnostics. |

For a single MCP client, call the `batch` tool with `action: "start"` and the manifest fields. Use `action: "status"` or `"cancel"` with the batch `id`. A blocking `"run"` would keep the same stdio connection busy. The offline action is `"plan"`.

## Recovery

When a known media ID still needs downloading, use `recover` before accepting a partial result. If Flow returned fewer IDs than requested, recovery cannot create the missing variants. Inspect the files and choose whether to accept the partial result or cancel the remaining rows. Cancellation is final even after successful recovery. For launch_uncertain use the returned status command. Do not send the job again.

Keep the original manifest and reference files private and unchanged. Checkpoints under `~/.local/share/gflow-rs/batches/` store IDs, modes, limits, progress and a digest of the manifest and working directory. They don't store prompts or attachment bytes. Files referenced by path remain external. The queue pins their SHA-256 digests and its default project. A different last project cannot redirect a resumed queue. A changed reference stops the batch before submission. Older queues acquire this snapshot on their first run after upgrade. Saving the queue reserves all row IDs, including waiting rows. Cancellation releases IDs of rows that never started. Claimed IDs remain reserved, including a failed first row. Use the batch ID to inspect cancelled rows. If older batches share a row ID, only that ID is blocked and the error lists the conflicting batches.

- After an interruption, inspect batch and job status first. To continue, pass the identical manifest to `run` or `start` from the same directory. Completed rows are skipped.
- A Flow security warning stops the current batch. Inspect the affected job before proceeding. Other batches remain independent. Old `paused` checkpoints load as `ready` and never start automatically.
- A row marked `delivery_failed` stops the queue. Use `recover` with that row’s job ID. A complete delivery updates the checkpoint when it matches the original job report. If that report is missing, status shows `generation_missing:true` and the recovered files under `delivery`. Submission remains uncertain and the queue stays stopped. Resume with the original manifest to run remaining rows. Recovery alone never starts a new job.
- An interrupted submission can advance only when the claimed job has a matching completed receipt. Partial or uncertain results stop the batch. A blocked pre-submit row never gets replayed. Check Flow before deciding whether to create a new batch for the remaining work.
- Cancellation is final. If it wins the race with the pre-click checkpoint, no generation click occurs for that row. Uploads and setting changes may already have occurred. If the checkpoint wins, `cancel_requested` protects later rows while the active result settles.
