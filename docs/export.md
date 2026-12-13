# Export a generated image or clip

Use `download` for the original file. Use `upscale` for a resolution listed in the Flow download menu. This operation does not generate a new prompt. It can still use a quota or spend credits. The current build has only been checked offline.

1. Find the existing project UUID and Flow media UUID in your job's result.
2. Run `gflow-rs upscale plan` with a JSON request on stdin for local validation.
3. Pass the same request to `gflow-rs upscale options` to open the project and inspect the menu without selecting a size. Check the returned `offers` for the exact resolution and price.
4. Only after approval, use `gflow-rs upscale run` with an unused job UUID in `id`. Read `gflow-rs status ID` if interrupted. An uncertain result can be billed. Don't repeat it automatically.

This offline example uses placeholder IDs.

```sh
gflow-rs upscale plan <<'JSON'
{
  "project": "11111111-1111-4111-8111-111111111111",
  "media_id": "22222222-2222-4222-8222-222222222222",
  "mode": "image",
  "resolution": "4K"
}
JSON
```

| Mode | Requestable resolution | Conditions |
| --- | --- | --- |
| `image` | `2K`, `4K`, `8K` | Generated image in Flow. Only an enabled option for that image can be selected. Paid image requests are refused. |
| `video` | `720p`, `1080p` | Unbilled export only. Availability varies by clip. |
| `video` | `4K` | Requires a readable, stable quote, positive `max_credits` and a process limit `GFLOW_RS_VIDEO_BUDGET` at least as large as the job cap. |

[Google's image guide](https://support.google.com/flow/answer/16729550?co=GENIE.Platform%3DDesktop&hl=en) lists 4K for Ultra and 8K only for Ultra on the web with a native 2K Nano Banana 3 source. The browser checks the offer on the selected media. It cannot independently prove the source model from a UUID. A local plan makes no claim about availability. The discovery response can include additional menu sizes that cannot be requested by this client. A null price means the label lacked a numeric quote. By default the command refuses to proceed. If the owner has confirmed an unpriced image or 720p/1080p video option is included in their plan, they can explicitly set `"allow_unpriced":true` for that export. This still rejects ambiguous or positive prices and is unavailable for 4K video.

`out` accepts an existing destination directory or a new filename matching the actual file type. A directory is safest when the image format is unknown. A verified copy stays in the private job directory. When an optional copy fails, the report keeps `state: complete`, sets `output_saved` to false and reports `output_error`. Copy the verified file from `files[0].path` instead of requesting another export. The client checks the format and minimum dimensions before publishing. It never stretches a smaller download locally.

The MCP tool is `upscale`. Pass `action` as `plan`, `options` or `run` alongside the same fields.

The project grid must show one matching tile. A missing tile, disabled or ambiguous resolution, blocked control, changed price or security warning stops the operation. The client never retries an export or lowers its resolution.
