# Inspect Flow and create a project

These commands start Chrome with your dedicated Flow profile. They never submit a generation. The browser paths in 0.5.0 still need live confirmation.

## Check access and credits

- `gflow-rs doctor live` opens the projects page and checks for its creation control without clicking. A ready page doesn't prove Google will accept a generation.
- `gflow-rs doctor live --deep PROJECT` checks the composer, settings, upload menu, ingredient button and submit control without clicking or changing a draft. MCP accepts `doctor` with `live: true` and a `project` UUID. Inspect `ready` and individual `controls`. This does not test a file upload or grant consent.
- `gflow-rs credits` reads the credit balance from the page's own network reply. If it can't confirm the amount, it returns an error. This value is separate from the daily image quota, job quote and local budget.

The MCP calls are `doctor` with `{"live":true}` and `credits` with `{}`.

## Inspect one model

Choose an existing project UUID and use a model label from `gflow-rs models image "$PROJECT"` or `gflow-rs models video "$PROJECT"`.

```sh
echo '{"model":"Nano Banana 3"}' | gflow-rs options image "$PROJECT"
echo '{"model":"Omni 1.2 Flash","references":true}' | gflow-rs options video "$PROJECT"
```

The optional JSON object selects the model and, for video, whether to inspect reference mode instead of frame mode. Omitting `model` uses the CLI default. The MCP tool `options` also takes `mode` and `project`.

Flow may remember the selected mode and model. The response lists enabled controls in the current composer, including aspect ratios, output counts, resolutions, thinking levels and durations in seconds where recognized. The tool reads the displayed settings without testing every combination. An empty field means the inspector could not identify choices for that control. A newly discovered option can still be outside the local command's accepted range. Use `plan` to validate input, then `check` to confirm one selection and its quote. The CLI's reference limits are local ceilings.

## Create and name one project

This writes to your Flow account. Keep the request UUID until you've verified the result.

```sh
ID=$(cat /proc/sys/kernel/random/uuid)
printf '{"id":"%s","name":"Product photos"}\n' "$ID" | gflow-rs project create
gflow-rs status "$ID"
```

The MCP tool `project_create` takes the same fields. The local reservation blocks a second attempt with that UUID. Creation is disabled during a security pause.

| Saved state | Meaning |
| --- | --- |
| `project_create_uncertain` | The request was reserved. Inspect the Flow project list before trying again. |
| `project_created` | Flow returned the new project UUID. Reuse it even if the requested name wasn't confirmed. |
| `project_named` | Flow confirmed the new UUID and requested name. Use the returned `project` for jobs. |
