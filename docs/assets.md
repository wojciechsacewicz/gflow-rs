# Reusing Flow images and characters

The CLI caches confirmed uploads by content hash within the local profile and project. It reuses an upload only if the visible project grid confirms the same unique filename and media ID. Hidden or missing tiles may require another upload.

To use one local file in several jobs, call `gflow-rs upload` once. This sends the file to the selected Flow project. Uploading requires an active session and the owner's prior acceptance of any required terms.

```json
{
  "id": "11111111-1111-4111-8111-111111111111",
  "project": "22222222-2222-4222-8222-222222222222",
  "path": "reference.png"
}
```

Replace the example IDs and file path. Send the object on stdin or as arguments to the MCP `upload` tool. Use a PNG, JPEG or WebP of at most 32 MiB. The browser uploads a copy with a random filename. The local original stays unchanged.

An `uploaded` result includes the project's `media_id`. Keep that value for future jobs. Use the job ID for `gflow-rs status ID`. An interrupted upload can leave `upload_uncertain` in the report. Check the project before doing anything else. The uploaded asset may still be there. No upload is retried automatically.

## Inputs for image and video jobs

| Field | Accepts | When to use it |
| --- | --- | --- |
| `refs` | Local image paths | Upload during generation |
| `ref_ids` | Same-project image UUIDs | Reuse a previous upload or generated image |
| `characters` | Saved character names, without the leading @ | Attach existing characters by their exact titles |
| `frames` | Local image paths | Set the first and optionally last video frame |
| `frame_ids` | Same-project image UUIDs | Set video frames without uploading |

The first three lists share a combined limit of 14 for images and 7 for video. For frame-based video, use either `frames` or `frame_ids`, in start/end order. Leave all references and characters out. Two frames limit the clip to 10 seconds. For Veo references, set `duration` to 8.

```json
{
  "project": "22222222-2222-4222-8222-222222222222",
  "prompt": "A portrait at the lighthouse in soft evening light",
  "ref_ids": ["33333333-3333-4333-8333-333333333333"],
  "characters": ["Harper"]
}
```

Use `plan image` for offline validation. Submit with `image` and keep the returned ID. A successful plan or quote doesn't prove that a particular asset will bind. No files are uploaded by `plan` or `check`.

## How matching works

The picker uses a project image's visible grid thumbnail to disambiguate duplicate captions. For a file uploaded here, a private project-scoped record under `~/.local/share/gflow-rs/uploads` also stores its generated search name. An older image outside the rendered grid may be unavailable. A missing match, an ambiguous title, an unexpected chip type, a changed project or a consent prompt stops the job. The tool never falls back to another project or automatically grants consent.

Attachment handling in 0.5.0 still needs signed-in verification against Flow.
