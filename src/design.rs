use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageFormat, ImageReader, Limits};
use quick_xml::{
    NsReader,
    events::{BytesStart, Event},
    name::{Namespace, ResolveResult},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    ffi::CString,
    fs,
    io::{Cursor, Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};
use uuid::Uuid;

const MAX_LAYERS: usize = 32;
const MAX_PNG: usize = 32 << 20;
const MAX_TOTAL: usize = 64 << 20;
const MAX_SVG: usize = 96 << 20;
const PREFIX: &[u8] = b"data:image/png;base64,";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Compose {
    layers: Vec<PathBuf>,
    out: PathBuf,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Extract {
    source: PathBuf,
    out: PathBuf,
}

pub fn run(action: &str, input: Value) -> Result<Value> {
    let (dest, mut result) = match action {
        "svg" => {
            let req: Compose = serde_json::from_value(input)
                .map_err(|_| anyhow::anyhow!("expected layers and out"))?;
            ensure!(
                req.out
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("svg")),
                "expected .svg output"
            );
            let result = publish(&req.out, |stage| compose(stage, &req.layers))?;
            (req.out, result)
        }
        "layers" => {
            let req: Extract = serde_json::from_value(input)
                .map_err(|_| anyhow::anyhow!("expected source and out"))?;
            let result = publish(&req.out, |stage| extract(stage, &req.source, &req.out))?;
            (req.out, result)
        }
        _ => bail!("expected design svg or design layers"),
    };
    result["origin"] = json!("local");
    result["submitted"] = json!(false);
    result["path"] = json!(dest);
    Ok(result)
}

fn publish(out: &Path, build: impl FnOnce(&Path) -> Result<Value>) -> Result<Value> {
    let parent = out.parent().context("missing output path")?;
    ensure!(!out.try_exists()?, "output already exists");
    let tmp = parent.join(format!(".gflow-design-{}", Uuid::new_v4()));
    fs::DirBuilder::new().mode(0o700).create(&tmp)?;
    let stage = tmp.join("result");
    let result = build(&stage).and_then(|v| {
        let src = CString::new(stage.as_os_str().as_bytes())?;
        let dst = CString::new(out.as_os_str().as_bytes())?;
        // renameat2 publishes either a file or directory without replacing a concurrent writer.
        if unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                src.as_ptr(),
                libc::AT_FDCWD,
                dst.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        } != 0
        {
            return Err(std::io::Error::last_os_error()).context("cannot publish design output");
        }
        Ok(v)
    });
    let _ = fs::remove_dir_all(tmp);
    result
}

fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let file = fs::File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= limit as u64,
        "expected a regular file within the size limit"
    );
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit, "input too large");
    Ok(bytes)
}

fn validate(raw: &[u8], total: &mut usize) -> Result<(u32, u32)> {
    ensure!(
        raw.len() <= MAX_PNG && raw.len() <= MAX_TOTAL - *total,
        "PNG input too large"
    );
    *total += raw.len();
    let mut reader = ImageReader::with_format(Cursor::new(raw), ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|_| anyhow::anyhow!("invalid or oversized PNG"))?;
    Ok((image.width(), image.height()))
}

fn compose(stage: &Path, layers: &[PathBuf]) -> Result<Value> {
    ensure!(
        (1..=MAX_LAYERS).contains(&layers.len()),
        "expected 1 to 32 PNGs"
    );
    let mut svg = fs::File::options()
        .mode(0o600)
        .create_new(true)
        .write(true)
        .open(stage)?;
    let mut total = 0;
    let mut canvas = None;
    for (i, path) in layers.iter().enumerate() {
        let png = read(path, MAX_PNG.min(MAX_TOTAL - total))?;
        let (w, h) = validate(&png, &mut total)?;
        match canvas {
            None => {
                canvas = Some((w, h));
                writeln!(
                    svg,
                    r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" width="{w}" height="{h}" viewBox="0 0 {w} {h}">"#
                )?;
            }
            Some(size) => ensure!(size == (w, h), "layers must share a canvas size"),
        }
        let n = i + 1;
        writeln!(
            svg,
            r#"<g id="layer-{n:02}" inkscape:label="Layer {n}" inkscape:groupmode="layer"><image width="{w}" height="{h}" href="data:image/png;base64,{}"/></g>"#,
            STANDARD.encode(&png)
        )?;
    }
    writeln!(svg, "</svg>")?;
    let (width, height) = canvas.context("missing canvas")?;
    Ok(json!({"count":layers.len(),"width":width,"height":height}))
}

fn embedded_png(node: &BytesStart<'_>) -> Result<Vec<u8>> {
    let mut data = None;
    for attr in node.attributes() {
        let attr = attr.context("invalid SVG attribute")?;
        if matches!(attr.key.as_ref(), b"href" | b"xlink:href") {
            ensure!(data.is_none(), "ambiguous image source");
            let payload = attr
                .value
                .strip_prefix(PREFIX)
                .context("only embedded base64 PNGs are supported")?;
            let compact;
            let payload = if payload.iter().any(u8::is_ascii_whitespace) {
                compact = payload
                    .iter()
                    .copied()
                    .filter(|b| !b.is_ascii_whitespace())
                    .collect::<Vec<_>>();
                compact.as_slice()
            } else {
                payload
            };
            ensure!(
                payload.len() <= MAX_PNG.div_ceil(3) * 4,
                "encoded PNG too large"
            );
            data = Some(STANDARD.decode(payload).context("invalid base64 PNG")?);
        }
    }
    data.context("missing embedded PNG")
}

fn extract(stage: &Path, source: &Path, out: &Path) -> Result<Value> {
    let bytes = read(source, MAX_SVG)?;
    let mut reader = NsReader::from_str(std::str::from_utf8(&bytes).context("expected UTF-8 SVG")?);
    reader.config_mut().expand_empty_elements = true;
    fs::DirBuilder::new().mode(0o700).create(stage)?;
    let (mut depth, mut root, mut total) = (0usize, false, 0);
    let mut layers = Vec::new();
    loop {
        let (ns, event) = reader
            .read_resolved_event()
            .map_err(|_| anyhow::anyhow!("malformed SVG"))?;
        match event {
            Event::Start(node) => {
                let svg = matches!(
                    ns,
                    ResolveResult::Unbound
                        | ResolveResult::Bound(Namespace(b"http://www.w3.org/2000/svg"))
                );
                if depth == 0 {
                    ensure!(
                        !root && svg && node.local_name().as_ref() == b"svg",
                        "expected one SVG root"
                    );
                    root = true;
                }
                depth += 1;
                ensure!(depth <= 128, "SVG nesting too deep");
                if !svg || node.local_name().as_ref() != b"image" {
                    continue;
                }
                ensure!(layers.len() < MAX_LAYERS, "too many layers");
                let png = embedded_png(&node)?;
                let (width, height) = validate(&png, &mut total)?;
                let name = format!("layer-{:02}.png", layers.len() + 1);
                fs::write(stage.join(&name), png)?;
                layers.push(json!({"path":out.join(name),"width":width,"height":height}));
            }
            Event::End(_) => depth = depth.checked_sub(1).context("unexpected closing tag")?,
            Event::DocType(_) => bail!("SVG document types are not supported"),
            Event::Eof => break,
            Event::Text(text) if depth == 0 => ensure!(
                text.iter().all(u8::is_ascii_whitespace),
                "unexpected text outside SVG"
            ),
            _ => {}
        }
    }
    ensure!(
        depth == 0 && !layers.is_empty(),
        "expected a complete SVG containing embedded PNGs"
    );
    Ok(json!({"count":layers.len(),"layers":layers}))
}
