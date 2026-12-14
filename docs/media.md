# Save and recover media

Every generation has a local job UUID (`id`). Each output has a Flow UUID (`media_id`). A video can have multiple versions, each with a separate `workflow_id`. Keep the job ID if the client disconnects.

Generation diagnostics show how far attribution got. `awaiting_submit` means no matched submission reply yet. `matched_reply` requires one observed request for this project and a matching RPC reply. `identified` means the reply or its linked status identified a media ID in the project. A new tile alone never counts as success. The grid can supply an image URL only for an already identified ID. These signals do not confirm billing.

## When the result link is missing

For images, the client can load the original through the signed-in browser when Flow displays a thumbnail on its own host. It checks the media identity, decodes the original and verifies its aspect ratio before saving. A tile with an unsupported source cannot be downloaded.

For video, Flow can identify the clip before sending its download link. Once every requested clip has a confirmed ID, the client checks the editor for any missing links when all clips report completion, after 20 quiet seconds with no pending tiles, or at the end of the result wait. It verifies the project, media ID, workflow version and file size. A successful lookup sets `diagnostics.editor_recovery` to `true`. If lookup fails, keep the job ID and use `recover` later. Neither path submits another prompt.

If the original receipt is missing or unreadable, recovery can still return verified files. In that case, status shows `generation_missing` or `generation_damaged`, `submitted: null` and a separate `delivery`. Inspect Flow before continuing. The queue stays stopped and the original receipt is preserved.

If a destination disappears after recovery, `status` keeps the historical paths under `delivery` and marks `delivery_unavailable`. Check `files` for usable cached copies. If a file was delivered but its receipt could not be saved, the CLI returns a nonzero exit and MCP reports an error. Keep the files in the response and do not resubmit.

## Repair a damaged copy

A full status checks the file against the recorded SHA-256 when available. If a delivered file moves or changes, look for `original_path` and use the verified replacement in `path`. A null path means no verified copy is available. Library listings alone do not prove file integrity.

Recovery first tries a matching local output. A later recovery without an output directory keeps the previous external copy available for repair. If you get `cache_damaged` with `next: recover_with_repair`, allow a fresh download of the same medium.

```sh
printf '{"id":"%s","repair":true}\n' "$JOB_ID" | gflow-rs recover
```

The replacement needs the recorded digest and format. Keep the old copy until verification succeeds. A missing generation receipt still leaves the submission uncertain. Recovery cannot resolve an unknown charge.

## Pick the destination

Set `out` in the job JSON. For one result, use a directory or a new file path such as `renders/poster.jpg`. For multiple results, use a directory. Missing parent directories are created at execution. A new path without an extension is treated as a directory. The CLI names each file in that directory after its media ID. Relative paths start in the caller's working directory. MCP paths start in the server's working directory.

Choose a directory if you don't know the format. For images, the CLI adjusts a mismatched image suffix to the verified format. For example, a JPEG requested as `poster.png` is saved as `poster.jpg`. Read `files[].path` for the actual destination. The CLI preserves the original bytes and refuses to replace either existing file. Local results stay in private storage even if the destination fails. A failed copy can follow a successful generation. Use a fresh destination and recover instead of submitting another job.

## Find a result

Run `gflow-rs library` for the local list or filter by project.

```sh
printf '{"project":"%s"}\n' "$PROJECT" | gflow-rs library
```

Each entry includes the job ID, project, media ID, mode, aspect and private cache path. A null path means the ID was recorded but the file is absent. The library indexes generation manifests written since 0.5.0. It doesn't enumerate the entire Flow account.

## Recover a job

A completed image or video reply omits diagnostic details. Read `status ID` to see them. If a job returns `delivery_failed` with `next: "recover"`, use the original job ID with a fresh destination. Never submit the prompt again to fix a download.

```sh
mkdir -p renders
printf '{"project":"%s","id":"%s","out":"renders"}\n' "$PROJECT" "$JOB_ID" | gflow-rs recover
```

Library and download responses list unreadable catalog records in `damaged_jobs` while keeping unrelated results available. The CLI verifies cached files first. When no local file exists, it needs an active session and a verifiable result in the original project. Recovery never sends a generation prompt. It preserves the original job report and returns a separate delivery receipt with `state` set to `complete` or `partial`. Partial results return exit code 2 with `requested`, `delivered`, `missing` and the available files. After recovery, `status ID` shows the latest delivery. If the original report is missing, `generation_missing:true` and `submitted:null` indicate that delivery alone cannot establish submission. If no IDs were captured, inspect Flow before attempting another generation.

## Download one media ID

```sh
printf '{"project":"%s","media_id":"%s","mode":"image","aspect":"16:9","out":"renders"}\n' "$PROJECT" "$MEDIA_ID" | gflow-rs download
```

For a known ID, project, mode and aspect are optional. Recovery infers the project from the job record. For other IDs include both. Choose `image` or `video`. If multiple jobs name the same media ID, recover by job to identify the version. The same JSON objects work with the `library`, `recover` and `download` MCP tools.

The remote path requires the exact image ID on a currently rendered project tile. A virtualized grid may hide older images. Clip retrieval requires the editor's record to identify the project, media, version and byte length. Changed layouts, missing IDs or a security challenge can stop delivery. These remote paths still need verification against a live project. The catalog never stores signed delivery URLs.
