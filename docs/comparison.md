# Which client fits your workflow?

Choose **gflow-rs** for a Linux agent that starts a process per request, wants explicit native image size and needs a local receipt for each job. Choose **gflow-cli** for a larger production pipeline with movie manifests, character management, narration, subtitles or HTTP serving.

This compares [gflow-cli 0.117.0 at 1745f2b1](https://github.com/ffroliva/gflow-cli/tree/1745f2b19bfd33951ad37b2c9d72818dd14f5033) with gflow-rs 0.5.0. The table covers implemented commands. Account access, availability and successful delivery are separate questions. The Rust release was tested offline. See [measurements](benchmarks/README.md) and [upstream limitations](https://github.com/ffroliva/gflow-cli/blob/1745f2b19bfd33951ad37b2c9d72818dd14f5033/docs/CAPABILITIES.md).

| Need | gflow-cli | gflow-rs |
| --- | --- | --- |
| Agent integration | 37 MCP tools, HTTP serving | 20 stdio MCP tools, JSON CLI |
| Model selection | Model keys and catalog | Exact menu labels and [option discovery](discovery.md) in one project |
| Nano Banana 3 | 14 ratios in UI, thinking and count | 14 ratios, 1–4 results, low/medium/high thinking, native 1K or 2K |
| Image inputs | Local files, IDs, characters | [Upload](assets.md), local files, same-project image IDs, saved character names |
| Multiple prompts | Image batches, dependent rows, movie manifests | [Serial image and video jobs](batch.md), combined cap, background status, cancel and checkpoints |
| Bigger downloads | Image up to 4K, video up to 4K, GIF | [Menu export](export.md) including 8K image if offered, video up to 4K |
| Layers and SVG | Generate layers and SVG in Flow | [Compose or extract existing PNG layers locally](design.md) |
| Omni 1.2 Flash | Text, frames or references | Text, start/end frames or references, 360p or 720p, duration, count |
| Edit and extend | Edit, extend, chain, assemble | [Edit or extend one existing project clip](clips.md) |
| Recover media | Synced catalog and download | [Local library](media.md), recovery by job and download by media ID |
| Project and account | Multiple profiles, project and character management | One dedicated profile per Linux user, list/create projects, credit balance |
| After a security refusal | Behavior varies by operation | From 0.5.4 the operation stops without locking future jobs. No automatic resubmission. |

A newly listed model can work with the existing controls. A different duration range, attachment picker or result format can require a client update. Use `options` for choices, `plan` for local validation and `check` for the displayed settings and quote. None proves Google will accept the request.
