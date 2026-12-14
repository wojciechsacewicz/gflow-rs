use super::*;
use crate::diagnostics;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::time::{Duration, Instant};

const MAX_FILE: u64 = 32 << 20;

fn check_size(path: &Path) -> Result<()> {
    let meta = fs::metadata(path).context("missing upload")?;
    ensure!(
        meta.is_file() && meta.len() <= MAX_FILE,
        "invalid upload size or type"
    );
    Ok(())
}

fn extension(format: Option<image::ImageFormat>) -> Result<&'static str> {
    Ok(match format {
        Some(image::ImageFormat::Png) => "png",
        Some(image::ImageFormat::Jpeg) => "jpg",
        Some(image::ImageFormat::WebP) => "webp",
        _ => bail!("expected a PNG, JPEG or WebP upload"),
    })
}

pub(super) struct Image {
    name: String,
    bytes: Vec<u8>,
    pub(super) digest: String,
}

impl Image {
    pub(super) fn read(path: &Path, expected: Option<&str>) -> Result<Self> {
        check_size(path)?;
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(MAX_FILE + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= MAX_FILE, "upload exceeds 32 MiB");
        let mut reader = image::ImageReader::new(Cursor::new(&bytes)).with_guessed_format()?;
        let ext = extension(reader.format())?;
        use sha2::{Digest, Sha256};
        let digest = crate::hex_digest(&Sha256::digest(&bytes));
        if let Some(expected) = expected {
            ensure!(digest == expected, "reference changed after validation");
        } else {
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(16384);
            limits.max_image_height = Some(16384);
            limits.max_alloc = Some(256 << 20);
            reader.limits(limits);
            reader
                .decode()
                .map_err(|_| anyhow::anyhow!("invalid image data"))?;
        }
        Ok(Self {
            digest,
            name: format!("{}.{ext}", Uuid::new_v4().simple()),
            bytes,
        })
    }

    pub(super) fn send(self, b: &mut Browser, dir: &Path, project: Uuid) -> Result<Uuid> {
        let cache = store(project)?.join("by-content").join(&self.digest);
        if let Ok(raw) = fs::read(cache.join("status.json"))
            && let Ok(id) = serde_json::from_slice::<Uuid>(&raw)
            && let Some(name) = caption(project, id)?
        {
            let tiles = b.action("uploaded", &json!({"project":project,"name":name}))?;
            if tiles["ids"] == json!([id]) {
                return Ok(id);
            }
        }
        let node = chooser(b, project)?;
        let copy = dir.join(&self.name);
        let mut file = fs::File::create_new(&copy)?;
        let result = (|| -> Result<Uuid> {
            file.write_all(&self.bytes)?;
            drop(file);
            b.call(
                "Network.enable",
                json!({"maxResourceBufferSize":8388608,"maxTotalBufferSize":33554432,"maxPostDataSize":1024}),
            )?;
            b.begin_capture();
            b.action("grid", &json!({"project":project}))?;
            b.call(
                "DOM.setFileInputFiles",
                json!({"files":[copy],"backendNodeId":node}),
            )?;
            let id = receive(b, project, &self.name)?;
            b.call("Network.disable", json!({}))?;
            let folder = store(project)?;
            fs::create_dir_all(&folder)?;
            let mut record = fs::File::create_new(folder.join(id.to_string()))?;
            record.write_all(self.name.as_bytes())?;
            record.sync_all()?;
            if fs::create_dir_all(&cache).is_ok() {
                let _ = flow::save(&cache, &json!(id));
            }
            Ok(id)
        })();
        let cleanup = fs::remove_file(copy);
        let media_id = result?;
        cleanup?;
        Ok(media_id)
    }
}

pub(super) fn chooser(b: &mut Browser, project: Uuid) -> Result<u64> {
    b.call("Page.enable", json!({}))?;
    b.call(
        "Page.setInterceptFileChooserDialog",
        json!({"enabled":true}),
    )?;
    b.chooser = None;
    b.action("upload", &json!({"project":project}))?;
    b.await_chooser()?;
    b.chooser.take().context("upload chooser unavailable")
}

fn store(project: Uuid) -> Result<PathBuf> {
    Ok(home()?.join("uploads").join(project.to_string()))
}

pub(super) fn caption(project: Uuid, id: Uuid) -> Result<Option<String>> {
    let path = store(project)?.join(id.to_string());
    if !path.try_exists()? {
        return Ok(None);
    }
    let name = fs::read_to_string(path)?;
    ensure!(
        name.split_once('.')
            .is_some_and(|(stem, ext)| stem.len() == 32
                && Uuid::parse_str(stem).is_ok()
                && matches!(ext, "jpg" | "png" | "webp")),
        "invalid upload record"
    );
    Ok(Some(name))
}

fn receive(b: &mut Browser, project: Uuid, name: &str) -> Result<Uuid> {
    let start = Instant::now();
    let mut verify_tile = false;
    while start.elapsed() < Duration::from_secs(60) {
        b.await_reply(Duration::from_millis(300))?;
        let grid = b.action("uploaded", &json!({"project":project,"name":name}));
        let mut found = None;
        while let Some(reply) = b.responses.pop() {
            ensure!(
                reply.status != 403,
                "security challenge, check Flow before trying again"
            );
            let body = b.call("Network.getResponseBody", json!({"requestId":reply.id}))?;
            let text = body["body"]
                .as_str()
                .filter(|_| body["base64Encoded"] != true)
                .unwrap_or_default();
            if reply.rpc.as_deref() != Some("maseQ")
                && !text.contains("PUBLIC_ERROR_UNUSUAL_ACTIVITY")
            {
                continue;
            }
            let frames = match diagnostics::inspect(
                text,
                reply.status,
                reply.rpc.as_deref(),
                false,
                false,
                &mut Value::Null,
            ) {
                Err(error) if crate::security_stop(&error.to_string()) => return Err(error),
                result => result,
            };
            if reply.rpc.as_deref() == Some("maseQ") {
                found = Some(if found.is_none() && !verify_tile {
                    frames.and_then(|rows| upload_id(&rows, project))
                } else {
                    Err(anyhow::anyhow!("ambiguous upload response"))
                });
            }
        }
        let tiles = grid?;
        if let Some(result) = found {
            if let Some(id) = result? {
                return Ok(id);
            }
            verify_tile = true;
        }
        if verify_tile {
            match tiles["ids"]
                .as_array()
                .context("missing upload grid")?
                .as_slice()
            {
                [] => continue,
                [id] => {
                    let id = Uuid::parse_str(id.as_str().context("invalid upload tile")?)?;
                    ensure!(!id.is_nil() && id != project, "invalid uploaded media id");
                    return Ok(id);
                }
                _ => bail!("ambiguous uploaded filename"),
            }
        }
    }
    bail!("upload not confirmed, inspect the project before another upload")
}

fn upload_id(frames: &[Value], project: Uuid) -> Result<Option<Uuid>> {
    let mut uploads = frames.iter().filter(|row| row[1] == "maseQ");
    let frame = uploads.next().context("missing upload reply")?;
    ensure!(uploads.next().is_none(), "ambiguous upload reply");
    ensure!(frame[5].is_null(), "upload refused");
    let payload: Value =
        serde_json::from_str(frame[2].as_str().context("missing upload response")?)
            .context("invalid upload response")?;
    let id = |v: &Value| v.as_str().and_then(|s| Uuid::parse_str(s).ok());
    let rows = payload.as_array().context("invalid upload data")?;
    ensure!(!rows.is_empty(), "empty upload data");
    let items = if payload[0].is_array() {
        rows.as_slice()
    } else {
        std::slice::from_ref(&payload)
    };
    let mut found = None;
    for item in items {
        if let Some(owner) = id(&item[1]) {
            ensure!(owner == project, "upload project mismatch");
            let media = id(&item[0]).context("missing upload media id")?;
            ensure!(
                !media.is_nil() && media != project,
                "invalid upload media id"
            );
            ensure!(found.replace(media).is_none(), "ambiguous upload reply");
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upload_reply_must_name_one_media_id_in_the_expected_project() -> Result<()> {
        let project = Uuid::new_v4();
        let media = Uuid::new_v4();
        let reply = |data: Value| {
            json!([
                "wrb.fr",
                "maseQ",
                data.to_string(),
                null,
                null,
                null,
                "generic"
            ])
        };
        let frame = reply(json!([[media, project]]));
        let text = json!([frame]).to_string();
        let frames =
            diagnostics::inspect(&text, 200, Some("maseQ"), false, false, &mut Value::Null)?;
        assert_eq!(upload_id(&frames, project)?, Some(media));
        let extra = reply(json!([[media, project], ["metadata"]]));
        assert_eq!(
            upload_id(&[json!(["wrb.fr", "iFxMud"]), extra], project)?,
            Some(media)
        );
        assert!(
            upload_id(
                &[reply(json!([[media, project], [Uuid::new_v4(), project]]))],
                project
            )
            .is_err()
        );
        assert_eq!(upload_id(&[reply(json!([["metadata"]]))], project)?, None);
        assert!(upload_id(&frames, Uuid::new_v4()).is_err());
        assert!(upload_id(&[frame.clone(), frame], project).is_err());
        assert!(upload_id(&[reply(json!([project, project]))], project).is_err());
        assert!(
            upload_id(
                &[json!(["wrb.fr", "maseQ", null, null, null, [7, media]])],
                project
            )
            .is_err()
        );
        Ok(())
    }
}
