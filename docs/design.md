# Local SVG and PNG layers

Use these commands when you already have separate PNGs or an SVG with embedded PNGs. Both work offline, even when generation is paused. They never submit a prompt, spend credits or invoke Nano Banana 3. Separating a flat image into objects and generating vector artwork from text still require other tools.

## Compose an SVG

```sh
gflow-rs design svg <<'JSON'
{
  "layers": ["background.png", "product.png", "label.png"],
  "out": "poster.svg"
}
JSON
```

List files from back to front. Each PNG must use the same canvas size. Use transparent backgrounds where the layers overlap. The SVG embeds the original bytes and places each PNG in a separate Inkscape layer. You can move, hide or reorder those layers. The individual images remain raster graphics.

## Extract the original images

```sh
gflow-rs design layers <<'JSON'
{"source":"poster.svg","out":"assets"}
JSON
```

The result contains `assets/layer-01.png`, `assets/layer-02.png` and so on in document order. The JSON report lists the paths and dimensions. Extraction reads embedded base64 PNGs in SVG `image` elements with `href` or `xlink:href`. It doesn't follow links, execute scripts, or render vector shapes, text, cropping or transforms. An external image reference or a document type declaration stops the operation.

## Limits and MCP

Use the MCP tool `design` with the same input and an extra field `"action":"svg"` or `"action":"layers"`. Both report `"origin":"local"` and `"submitted":false`. Relative paths resolve from the client process working directory.

The output parent must exist and the destination must be new. A failed operation never publishes a partial destination. Use 1–32 layers, up to 32 MiB per PNG and 64 MiB total, and an SVG up to 96 MiB. PNG decoding has a 16,384 pixel limit on either axis and a 256 MiB allocation budget. Use regular input files rather than symlinks.
