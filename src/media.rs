use super::*;
use browser::Browser;
use catalog::attribution::Capture;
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

pub(crate) fn browser_image(url: &str) -> Option<String> {
    let source = original_image(url)?;
    Some(
        match source.strip_prefix("https://lh3.googleusercontent.com/asb/") {
            Some(token) => format!("https://flow.google.com/asb/{token}"),
            None => source,
        },
    )
}

pub fn save_result(
    b: &mut Browser,
    url: &str,
    target: &Path,
    aspect: &str,
    video: bool,
    size: Option<u64>,
) -> Result<Value> {
    if video {
        return download(url, target, aspect, video, size);
    }
    let source = browser_image(url).context("invalid Flow image URL")?;
    let data = b.original_bytes(&source)?;
    ensure!(
        !data.is_empty() && size.is_none_or(|n| n == data.len() as u64),
        "invalid image length"
    );
    let temp = target.with_extension(format!("{}.part", Uuid::new_v4().simple()));
    let mut file = crate::platform::file()
        .write(true)
        .create_new(true)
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
    ensure!(
        video
            && url.starts_with("https://flow-content.google/video/")
            && !url.contains(['"', '\\'])
            && !url.contains(char::is_whitespace)
            && !url.contains(char::is_control),
        "untrusted media URL"
    );
    let temp = target.with_extension(format!("{}.part", Uuid::new_v4().simple()));
    let file = crate::platform::file()
        .create_new(true)
        .write(true)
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
                "268435456",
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

pub fn digest(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut file = platform::file().read(true).open(path)?;
    ensure!(file.metadata()?.is_file(), "invalid media file");
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 128 * 1024];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(crate::hex_digest(&hash.finalize()))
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
    validate_dimensions(w, h, aspect)?;
    Ok(json!({"ext":ext,"width":w,"height":h,"sha256":digest(target)?}))
}

pub fn validate_dimensions(w: u64, h: u64, aspect: &str) -> Result<()> {
    ensure!(w > 0 && h > 0, "invalid dimensions");
    if !aspect.is_empty() {
        let (a, b) = aspect.split_once(':').context("invalid aspect")?;
        let expected = a.parse::<f64>()? / b.parse::<f64>()?;
        ensure!(
            (w as f64 / h as f64 / expected - 1.).abs() <= 0.05,
            "unexpected media aspect"
        );
    }
    Ok(())
}

fn finalize(source: &Path, target: &Path, aspect: &str, video: bool) -> Result<Value> {
    let mut verified = inspect(source, aspect, video)?;
    let path = target.with_extension(verified["ext"].as_str().context("missing format")?);
    crate::platform::file()
        .write(true)
        .open(source)?
        .sync_all()?;
    fs::hard_link(source, &path)
        .context("cannot save downloaded media without overwriting existing file")?;
    fs::remove_file(source)?;
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        crate::platform::sync_dir(dir)?;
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
    grid: &str,
) -> Result<Value> {
    let start = Instant::now();
    let mut capture = Capture::new(job, before)?;
    capture.report(diagnostics);
    let mut replies = 0;
    let mut grid_recovery = false;
    let mut seen_reply = false;
    let mut last_activity = start;
    let limit = Duration::from_secs(if job.duration.is_some() { 600 } else { 180 });
    let mut reads = 0u32;
    while start.elapsed() < limit {
        b.await_reply(Duration::from_millis(if job.duration.is_some() {
            1500
        } else {
            800
        }))?;
        reads += 1;
        diagnostics["grid_reads"] = json!(reads);
        let ui = b.read_grid(grid);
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
                            if reply.matched || security_stop(&error.to_string()) {
                                failure = Some(error);
                            } else {
                                diagnostics["unreadable"] = json!({"http_status":reply.status});
                            }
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
                    Err(error) => {
                        if reply.matched {
                            diagnostics["response"] = issue;
                            failure = Some(error);
                        } else {
                            diagnostics["unattributed_response"] = issue;
                        }
                        continue;
                    }
                    Ok(frames) => frames,
                };
                if !issue.is_null() {
                    if reply.matched
                        && issue["rpc"]
                            .as_str()
                            .is_some_and(|id| Some(id) == reply.rpc.as_deref())
                    {
                        diagnostics["response"] = issue;
                        failure = Some(anyhow::anyhow!("Flow operation failed, check job status"));
                    } else {
                        diagnostics["unattributed_response"] = issue;
                    }
                }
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
        capture.report(diagnostics);
        if previous_ids != metadata {
            catalog::record(job, dir, metadata)?;
        }
        if let Some(error) = failure {
            return Err(error);
        }
        let ui = ui?;
        if ui["failed"].as_u64() > before["failed"].as_u64() {
            let msg = &ui["failure"];
            if msg["access"] == true && msg["warning"] != true {
                diagnostics["response"] = json!({"reason":"permission_denied","source":"grid"});
                bail!("Flow access denied")
            }
            if msg["warning"] == true {
                bail!("security challenge, check Flow before trying again")
            }
            if msg["daily"] == true {
                diagnostics["response"] = json!({"reason":"model_daily_quota","source":"grid"});
                bail!("Flow daily limit reached")
            }
            if msg["limit"] == true {
                diagnostics["response"] = json!({"reason":"quota_exceeded","source":"grid"});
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
        capture.report(diagnostics);
        catalog::record(job, dir, capture.metadata())?;
        diagnostics["editor_recovery"] = json!(true);
    }
    let identified = capture.metadata();
    diagnostics["phase"] = json!("download");
    let results = capture.finish()?;
    let generation = start.elapsed().as_millis();
    let mut verified = vec![];
    for (asset, url) in results {
        let id = asset.media_id;
        let result = save_result(
            b,
            &url,
            &dir.join(format!("{id}.part")),
            job.aspect.as_deref().context("missing aspect")?,
            job.duration.is_some(),
            asset.bytes,
        );
        match result {
            Ok(file) => verified.push((file, asset)),
            Err(error) => {
                if !verified.is_empty() {
                    diagnostics["saved_files"] = json!(catalog::deliver(verified, None)?);
                }
                return Err(error);
            }
        }
    }
    diagnostics["phase"] = json!("publish");
    let outputs = catalog::deliver(verified, job.out.as_deref())?;
    let mut report = json!({"id":job.id,"grid_recovery":grid_recovery,"result_wait_ms":generation,"download_ms":start.elapsed().as_millis()-generation,"state":catalog::delivery(outputs.len(),job.count.unwrap()),"files":outputs,"retry":false});
    catalog::classify_partial(&mut report, &identified);
    if report["state"] == "delivery_failed" {
        return Err(diagnostics::JobReport(report).into());
    }
    Ok(report)
}

#[test]
fn verify_actual_downloads_and_reject_bad_images() -> Result<()> {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    fs::create_dir(&dir)?;
    let part = dir.join("result.part");
    use image::ImageFormat::{Jpeg, Png, WebP};
    for fmt in [Png, Jpeg, WebP] {
        image::RgbImage::new(320, 180).save_with_format(&part, fmt)?;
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
fn images_are_fetched_by_the_signed_in_browser_never_by_curl() {
    let token = "a_B-1";
    for url in [
        format!("https://lh3.googleusercontent.com/asb/{token}=w1600"),
        format!("https://flow.google.com/asb/{token}"),
    ] {
        assert_eq!(
            browser_image(&url),
            Some(format!("https://flow.google.com/asb/{token}=s0"))
        );
    }
    let content = "https://flow-content.google/image/x";
    assert_eq!(browser_image(content).as_deref(), Some(content));
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    fs::create_dir(&dir).unwrap();
    for url in [
        format!("https://lh3.googleusercontent.com/asb/{token}=s0"),
        content.to_owned(),
    ] {
        let err = download(&url, &dir.join("x.part"), "1:1", false, None).unwrap_err();
        assert_eq!(err.to_string(), "untrusted media URL");
    }
    fs::remove_dir_all(dir).unwrap();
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
