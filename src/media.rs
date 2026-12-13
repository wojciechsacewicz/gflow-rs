use super::*;
use browser::Browser;
use catalog::attribution::Capture;
use std::os::unix::fs::OpenOptionsExt;
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
pub(crate) fn walk<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
    if let Some(items) = v.as_array() {
        out.push(v);
        for child in items {
            walk(child, out)
        }
    }
}
pub fn original_image(src: &str) -> Option<String> {
    if src.starts_with("https://flow-content.google/image/") {
        return Some(src.to_owned());
    }
    let prefix = [
        "https://flow.google.com/asb/",
        "https://lh3.googleusercontent.com/asb/",
    ]
    .into_iter()
    .find(|host| src.starts_with(host))?;
    let token = src[prefix.len()..].split('=').next()?;
    (!token.is_empty()
        && token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')))
    .then(|| format!("{prefix}{token}=s0"))
}

pub fn save_result(
    b: &mut Browser,
    url: &str,
    target: &Path,
    aspect: &str,
    video: bool,
    size: Option<u64>,
) -> Result<Value> {
    if video || !url.starts_with("https://flow.google.com/asb/") {
        return download(url, target, aspect, video, size);
    }
    let source = original_image(url).context("invalid Flow image URL")?;
    let data = b.original_bytes(&source)?;
    ensure!(
        !data.is_empty() && size.is_none_or(|n| n == data.len() as u64),
        "invalid image length"
    );
    let temp = target.with_extension(format!("{}.part", Uuid::new_v4().simple()));
    let mut file = fs::File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let result = file
        .write_all(&data)
        .map_err(Into::into)
        .and_then(|_| finalize(&temp, target, aspect, false));
    let _ = fs::remove_file(temp);
    result
}

pub fn download(
    url: &str,
    target: &Path,
    aspect: &str,
    video: bool,
    size: Option<u64>,
) -> Result<Value> {
    let trusted = if video {
        url.starts_with("https://flow-content.google/video/")
    } else {
        url.starts_with("https://lh3.googleusercontent.com/asb/")
            || url.starts_with("https://flow-content.google/image/")
    };
    ensure!(
        trusted
            && !url.contains(['"', '\\'])
            && !url.contains(char::is_whitespace)
            && !url.contains(char::is_control),
        "untrusted media URL"
    );
    let temp = target.with_extension(format!("{}.part", Uuid::new_v4().simple()));
    let file = fs::File::options()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&temp)?;
    let result = (|| -> Result<Value> {
        let mut curl = Command::new("curl")
            .args([
                "-q",
                "--silent",
                "--fail",
                "--globoff",
                "--proto",
                "=https",
                "--max-filesize",
                if video { "268435456" } else { "67108864" },
                "--max-time",
                "60",
                "--config",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(file)
            .spawn()?;
        let sent = writeln!(curl.stdin.take().unwrap(), "url = \"{url}\"");
        let done = curl.wait()?;
        sent?;
        let len = temp.metadata()?.len();
        ensure!(
            done.success() && len > 1024 && size.is_none_or(|n| n == len),
            "download failed or size mismatch"
        );
        finalize(&temp, target, aspect, video)
    })();
    let _ = fs::remove_file(temp);
    result
}

pub fn inspect(target: &Path, aspect: &str, video: bool) -> Result<Value> {
    let (ext, w, h) = if video {
        let mut bytes = [0; 8];
        fs::File::open(target)?.read_exact(&mut bytes)?;
        ensure!(&bytes[4..] == b"ftyp", "unexpected clip format");
        let probe = Command::new("ffprobe")
            .args([
                "-f",
                "mov",
                "-protocol_whitelist",
                "file",
                "-v",
                "error",
                "-show_entries",
                "stream=width,height,codec_name",
                "-select_streams",
                "v:0",
                "-of",
                "json",
            ])
            .arg(target)
            .output()?;
        let data: Value = serde_json::from_slice(&probe.stdout)?;
        let s = &data["streams"][0];
        ensure!(
            probe.status.success()
                && matches!(
                    s["codec_name"].as_str(),
                    Some("h264" | "hevc" | "av1" | "vp9")
                ),
            "unexpected clip format"
        );
        (
            "mp4",
            s["width"].as_u64().context("missing width")?,
            s["height"].as_u64().context("missing height")?,
        )
    } else {
        let mut reader = image::ImageReader::open(target)?.with_guessed_format()?;
        let ext = match reader.format() {
            Some(image::ImageFormat::Png) => "png",
            Some(image::ImageFormat::Jpeg) => "jpg",
            Some(image::ImageFormat::WebP) => "webp",
            _ => bail!("unexpected media format"),
        };
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(16384);
        limits.max_image_height = Some(16384);
        limits.max_alloc = Some(256 << 20);
        reader.limits(limits);
        let decoded = reader
            .decode()
            .map_err(|_| anyhow::anyhow!("invalid image data"))?;
        (ext, u64::from(decoded.width()), u64::from(decoded.height()))
    };
    ensure!(w > 0 && h > 0, "invalid dimensions");
    if !aspect.is_empty() {
        let (a, b) = aspect.split_once(':').context("invalid aspect")?;
        let expected = a.parse::<f64>()? / b.parse::<f64>()?;
        ensure!(
            (w as f64 / h as f64 / expected - 1.).abs() <= 0.05,
            "unexpected media aspect"
        );
    }
    Ok(json!({"ext":ext,"width":w,"height":h}))
}

fn finalize(source: &Path, target: &Path, aspect: &str, video: bool) -> Result<Value> {
    let mut verified = inspect(source, aspect, video)?;
    let path = target.with_extension(verified["ext"].as_str().context("missing format")?);
    fs::File::open(source)?.sync_all()?;
    fs::hard_link(source, &path)
        .context("cannot save downloaded media without overwriting existing file")?;
    fs::remove_file(source)?;
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::File::open(dir)?.sync_all()?;
    }
    verified["path"] = json!(path);
    Ok(verified)
}
pub fn collect(
    b: &mut Browser,
    job: &Job,
    dir: &Path,
    before: &Value,
    diagnostics: &mut Value,
) -> Result<Value> {
    let start = Instant::now();
    let mut capture = Capture::new(job, before)?;
    capture.report(diagnostics);
    let mut replies = 0;
    let mut grid_recovery = false;
    let mut seen_reply = false;
    let mut last_activity = start;
    let limit = Duration::from_secs(if job.duration.is_some() { 600 } else { 180 });
    while start.elapsed() < limit {
        b.await_reply(Duration::from_millis(120))?;
        let ui = b.action("grid", &json!({"project":job.project}));
        let mut batches = Vec::new();
        let mut failure = None;
        while !b.responses.is_empty() {
            for reply in std::mem::take(&mut b.responses) {
                let body = if reply.status == 403 || reply.status == 0 {
                    Value::Null
                } else {
                    match b.call("Network.getResponseBody", json!({"requestId":reply.id})) {
                        Ok(body) => body,
                        Err(error) => {
                            failure = Some(error);
                            continue;
                        }
                    }
                };
                let text = body["body"]
                    .as_str()
                    .filter(|_| body["base64Encoded"] != true);
                let mut issue = Value::Null;
                let decoded = diagnostics::inspect(
                    text.unwrap_or_default(),
                    reply.status,
                    reply
                        .rpc
                        .as_deref()
                        .filter(|_| reply.matched && b.submit_requests == 1),
                    job.duration.is_some(),
                    seen_reply || failure.is_some(),
                    &mut issue,
                );
                if !issue.is_null() {
                    issue["matched_submit"] = json!(reply.matched && b.submit_requests == 1);
                }
                let frames = match decoded {
                    Err(error) if security_stop(&error.to_string()) => {
                        diagnostics["response"] = issue;
                        return Err(error);
                    }
                    Err(error)
                        if !issue["rpc"].is_null()
                            || reply
                                .rpc
                                .as_deref()
                                .and_then(diagnostics::operation)
                                .is_some_and(|op| {
                                    diagnostics::matches_mode(op, job.duration.is_some())
                                }) =>
                    {
                        diagnostics["response"] = issue;
                        failure = Some(error);
                        continue;
                    }
                    Err(_) => continue,
                    Ok(frames) => frames,
                };
                if frames.is_empty() {
                    if let Some(rpc) = reply.rpc.as_deref()
                        && let Some(op) = diagnostics::operation(rpc)
                        && diagnostics::matches_mode(op, job.duration.is_some())
                    {
                        diagnostics["unreadable"] =
                            json!({"operation":op,"http_status":reply.status});
                        seen_reply = true;
                    }
                    continue;
                }
                seen_reply = true;
                replies += 1;
                diagnostics["replies"] = json!(replies);
                batches.push((frames, if reply.matched { reply.rpc } else { None }));
            }
        }
        if ui.as_ref().is_err_and(|e| security_stop(&e.to_string())) {
            return ui;
        }
        if let Some(error) = failure {
            return Err(error);
        }
        ensure!(
            b.submit_requests <= 1,
            "ambiguous submit requests, inspect Flow"
        );
        if !batches.is_empty() {
            last_activity = Instant::now();
        }
        let previous_ids = capture.metadata();
        for (frames, matched_rpc) in batches {
            capture.observe(
                &frames,
                matched_rpc.as_deref().filter(|_| b.submit_requests == 1),
            )?;
        }
        let metadata = capture.metadata();
        if previous_ids != metadata {
            catalog::record(job, dir, metadata)?;
        }
        capture.report(diagnostics);
        let ui = ui?;
        if ui["failed"].as_u64() > before["failed"].as_u64() {
            let msg=b.eval(r#"(()=>{const e=document.querySelector('flow-error-tile,flow-failed-tile');const t=e?.innerText||'';return {warning:/unusual activity|suspicious activity|captcha|verify your/i.test(t),limit:/limit|quota|capacity/i.test(t),policy:/policy|guidelines/i.test(t),signin:/sign in/i.test(t),icons:[...(e?.querySelectorAll('mat-icon')||[])].map(e=>e.textContent).filter(v=>/^[a-z_]{1,32}$/.test(v))}})()"#)?;
            if msg["warning"] == true {
                bail!("security challenge, owner review required")
            }
            if msg["limit"] == true {
                bail!("Flow limit reached")
            }
            if msg["policy"] == true {
                bail!("Flow policy refusal")
            }
            if msg["signin"] == true {
                bail!("owner login required")
            }
            bail!(
                "Flow reported an unsuccessful generation (seen={seen_reply}, readable={replies}, matched_submit={}, indicators={msg})",
                capture.matched()
            );
        }
        grid_recovery |= capture.grid(&ui)?;
        if ui["pending"] != 0 {
            last_activity = Instant::now();
        }
        let idle = last_activity.elapsed() >= Duration::from_secs(20);
        if capture.complete() || capture.needs_editor(idle) {
            break;
        }
        if start.elapsed().as_secs() > 15 && !capture.matched() && ui["pending"] == 0 {
            bail!("no matched submit response, inspect Flow before retrying")
        }
    }
    ensure!(
        b.submit_requests == 1,
        "ambiguous submit count, inspect Flow"
    );
    if capture.needs_editor(true) {
        diagnostics["phase"] = json!("editor_recovery");
        capture.recover_video(b)?;
        catalog::record(job, dir, capture.metadata())?;
        diagnostics["editor_recovery"] = json!(true);
    }
    let results = capture.finish()?;
    diagnostics["phase"] = json!("download");
    let generation = start.elapsed().as_millis();
    let mut verified = vec![];
    for (asset, url) in results {
        let id = asset.media_id;
        let file = save_result(
            b,
            &url,
            &dir.join(format!("{id}.part")),
            job.aspect.as_deref().context("missing aspect")?,
            job.duration.is_some(),
            asset.bytes,
        )?;
        verified.push((file, asset));
    }
    diagnostics["phase"] = json!("publish");
    let outputs = catalog::deliver(verified, job.out.as_deref())?;
    Ok(
        json!({"id":job.id,"grid_recovery":grid_recovery,"result_wait_ms":generation,"download_ms":start.elapsed().as_millis()-generation,"state":catalog::delivery(outputs.len(),job.count.unwrap()),"files":outputs,"retry":false}),
    )
}

#[test]
fn verify_actual_downloads_and_reject_bad_images() -> Result<()> {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    fs::create_dir(&dir)?;
    let part = dir.join("result.part");
    for fmt in ["png", "mjpeg", "webp"] {
        let generated = Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=320x180",
                "-frames:v",
                "1",
                "-c:v",
                if fmt == "webp" { "libwebp" } else { fmt },
                "-threads",
                "1",
                "-f",
                "image2",
                "-y",
            ])
            .arg(&part)
            .status()?;
        ensure!(generated.success(), "generate test image");
        let bytes = fs::read(&part)?;
        assert!(finalize(&part, &part, "1:1", false).is_err());
        let v = finalize(&part, &part, "16:9", false)?;
        assert_eq!(v["width"], 320);
        assert_eq!(v["height"], 180);
        assert_eq!(fs::read(v["path"].as_str().unwrap())?, bytes);
        fs::write(&part, &bytes[..32])?;
        assert!(finalize(&part, &part, "16:9", false).is_err());
    }
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn pending_video_has_a_recoverable_id_without_a_signed_url() -> Result<()> {
    let id = Uuid::new_v4();
    let project = Uuid::new_v4();
    let workflow = Uuid::new_v4();
    let media = Uuid::new_v4();
    let dir = std::env::temp_dir().join(id.to_string());
    fs::create_dir(&dir)?;
    let job: Job = serde_json::from_value(
        json!({"project":project,"id":id,"prompt":"PRIVATE","aspect":"16:9","count":1,"duration":4}),
    )?;
    let payload = json!([
        [workflow, project, media, null, null, []],
        [
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            null,
            null,
            []
        ]
    ]);
    let mut capture = Capture::new(&job, &json!({"tiles":[]}))?;
    capture.observe(
        &[json!(["wrb.fr", "YhhmEf", payload.to_string()])],
        Some("YhhmEf"),
    )?;
    assert!(!capture.complete());
    assert_eq!(capture.metadata().len(), 1);
    catalog::record(&job, &dir, capture.metadata())?;
    let manifest = fs::read_to_string(dir.join("media.json"))?;
    let stored: Value = serde_json::from_str(&manifest)?;
    assert_eq!(stored["items"][0]["media_id"], json!(media));
    assert_eq!(stored["items"][0]["workflow_id"], json!(workflow));
    assert!(!manifest.contains("PRIVATE"));
    fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn original_preserves_the_flow_host_and_rejects_ambiguous_paths() {
    for host in ["flow.google.com", "lh3.googleusercontent.com"] {
        let base = format!("https://{host}/asb/a_B-1");
        assert_eq!(
            original_image(&format!("{base}=w1600")),
            Some(format!("{base}=s0"))
        );
    }
    for source in [
        "https://flow.google.com.evil.example/asb/a",
        "https://flow.google.com/asb/../file",
        "https://flow.google.com/asb/a?x",
        "https://flow.google.com/asb/=s0",
    ] {
        assert_eq!(original_image(source), None);
    }
}
