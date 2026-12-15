use super::*;
use browser::Browser;
use std::{
    path::Path,
    time::{Duration, Instant},
};

#[derive(Deserialize, serde::Serialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Image,
    Video,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    Preparing,
    SubmissionUncertain,
    Complete,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    project: Uuid,
    media_id: Uuid,
    mode: Kind,
    id: Option<Uuid>,
    resolution: Option<String>,
    out: Option<PathBuf>,
    #[serde(default)]
    max_credits: u32,
    #[serde(default)]
    allow_unpriced: bool,
}

impl Request {
    fn parse(input: &Value) -> Result<Self> {
        let mut job: Self = serde_json::from_value(input.clone())
            .map_err(|_| anyhow::anyhow!("invalid export request"))?;
        ensure!(
            !job.project.is_nil() && !job.media_id.is_nil() && job.project != job.media_id,
            "invalid export target"
        );
        if let Some(size) = job.resolution.as_mut() {
            *size = if size.ends_with(['k', 'K']) {
                size.to_ascii_uppercase()
            } else {
                size.to_ascii_lowercase()
            };
            ensure!(
                matches!(
                    (job.mode, size.as_str()),
                    (Kind::Image, "2K" | "4K" | "8K") | (Kind::Video, "720p" | "1080p" | "4K")
                ),
                "unsupported export size"
            );
        }
        ensure!(
            job.id.is_none_or(|id| !id.is_nil()),
            "invalid export job id"
        );
        ensure!(
            job.billed() || job.max_credits == 0,
            "credit_guard: budget only accepted for 4K video"
        );
        ensure!(
            !job.allow_unpriced || !job.billed(),
            "credit_guard: 4K video always requires a quote"
        );
        catalog::check_destination(job.out.as_deref(), 1, job.mode == Kind::Video)?;
        if let Some(dir) = job.out.as_ref().filter(|path| path.is_dir()) {
            let extensions = match job.mode {
                Kind::Image => &["png", "jpg", "webp"][..],
                Kind::Video => &["mp4"][..],
            };
            for ext in extensions {
                let child = dir.join(format!("{}.{ext}", job.media_id));
                ensure!(
                    child
                        .symlink_metadata()
                        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound),
                    "export path already exists"
                );
            }
        }
        Ok(job)
    }
    fn billed(&self) -> bool {
        self.mode == Kind::Video && self.resolution.as_deref() == Some("4K")
    }

    fn validate_run(&self) -> Result<()> {
        self.resolution
            .as_ref()
            .context("missing export resolution")?;
        if let Some(id) = self.id {
            batch::available(id, None)?;
        }
        Ok(())
    }

    fn destination(&self) -> Result<PathBuf> {
        let id = self.id.context("export requires a unique id UUID")?;
        self.validate_run()?;

        if self.billed() {
            ensure!(
                self.max_credits > 0,
                "credit_guard: 4K video requires a credit limit"
            );
        }
        Ok(home()?.join(id.to_string()))
    }

    fn report(&self) -> Value {
        json!({"operation":"upscale","project":self.project,"media_id":self.media_id,
            "mode":self.mode,"resolution":self.resolution,"max_credits":self.max_credits,
            "id":self.id,"submitted":false,"requires_quote":!self.allow_unpriced,"retry":false})
    }

    fn offer<'a>(&self, options: &'a Value) -> Result<&'a Value> {
        let size = self
            .resolution
            .as_deref()
            .context("missing export resolution")?;
        let mut matches = options["offers"]
            .as_array()
            .context("unreadable export menu")?
            .iter()
            .filter(|o| o["resolution"] == size);
        let row = matches
            .next()
            .context("resolution unavailable for this media")?;
        ensure!(
            matches.next().is_none() && row["enabled"] == true,
            "ambiguous or disabled export"
        );
        ensure!(
            row["ambiguous"] == false,
            "credit_guard: ambiguous export price"
        );
        let credits = &row["credits"];
        if !self.allow_unpriced || !credits.is_null() {
            ensure!(
                credits
                    .as_u64()
                    .is_some_and(|n| n <= u64::from(self.max_credits)),
                "credit_guard: missing or excessive export price"
            );
        }
        Ok(row)
    }
}

pub fn plan(input: &Value) -> Result<Value> {
    let job = Request::parse(input)?;
    job.validate_run()?;
    let mut plan = job.report();
    let mut missing = request::missing(job.mode == Kind::Video);
    if job.billed() && job.max_credits == 0 {
        missing.push("max_credits");
        plan["next"] = json!("set_max_credits");
    }
    plan["validated"] = json!(missing.is_empty());
    plan["missing_requirements"] = json!(missing);
    plan["requires_live_check"] = json!(true);
    Ok(plan)
}

pub fn preflight(input: &Value, submit: bool) -> Result<()> {
    let job = Request::parse(input)?;
    if submit {
        job.destination()?;
    }
    Ok(())
}

fn menu(b: &mut Browser, step: &str, spec: &Value) -> Result<Value> {
    let v = b.eval(&format!(
        "({})({}, {}, {})",
        include_str!("export/menu.js"),
        json!(step),
        spec,
        include_str!("credits.js")
    ))?;
    if let Some(error) = v["error"].as_str() {
        let diag = browser::format_dom_diag(&v["dom"]);
        if diag.is_empty() {
            bail!("Flow stopped: {error}")
        }
        bail!("Flow stopped: {error} ({diag})")
    }
    Ok(v)
}

fn download_path(b: &mut Browser, path: &Path) -> Result<()> {
    b.call(
        "Page.setDownloadBehavior",
        json!({"behavior":"allow","downloadPath":path}),
    )?;
    Ok(())
}

fn downloaded(dir: &Path) -> Result<Option<PathBuf>> {
    let mut ready = None;
    for entry in fs::read_dir(dir)? {
        let file = entry?;
        let path = file.path();
        if path.extension().is_some_and(|s| s == "crdownload")
            || file.file_name().as_encoded_bytes().starts_with(b".")
        {
            return Ok(None);
        }
        let metadata = match file.metadata() {
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        ensure!(
            metadata.is_file() && ready.is_none(),
            "unexpected export files"
        );
        if metadata.len() == 0 {
            return Ok(None);
        }
        ensure!(
            (1024..=1024 * 1024 * 1024).contains(&metadata.len()),
            "invalid export size"
        );
        ready = Some(path);
    }
    Ok(ready)
}

fn await_download(b: &mut Browser, job: &Request, dir: &Path, spec: &Value) -> Result<PathBuf> {
    let deadline =
        Instant::now() + Duration::from_secs(if job.mode == Kind::Video { 300 } else { 120 });
    while Instant::now() < deadline {
        b.await_reply(Duration::from_millis(150))?;
        menu(b, "watch", spec)?;
        for response in std::mem::take(&mut b.responses) {
            ensure!(response.status != 403, "security challenge");
            let r = b.call("Network.getResponseBody", json!({"requestId":response.id}))?;
            if let Some(text) = r["body"].as_str() {
                ensure!(
                    !text.contains("PUBLIC_ERROR_UNUSUAL_ACTIVITY"),
                    "security challenge"
                );
            }
        }
        if let Some(path) = downloaded(dir)? {
            return Ok(path);
        }
    }
    bail!("no completed export, check Flow before taking further action")
}

fn store(job: &Request, path: &Path, dir: &Path) -> Result<Value> {
    let video = job.mode == Kind::Video;
    let mut file = media::inspect(path, "", video)?;
    let w = file["width"].as_u64().context("missing width")?;
    let h = file["height"].as_u64().context("missing height")?;
    let enough = match (job.mode, job.resolution.as_deref()) {
        (Kind::Image, Some("2K")) => w.max(h) >= 1920,
        (Kind::Image, Some("4K")) => w.max(h) >= 3840,
        (Kind::Image, Some("8K")) => w.max(h) >= 7680,
        (Kind::Video, Some("720p")) => w.min(h) >= 720,
        (Kind::Video, Some("1080p")) => w.min(h) >= 1080,
        (Kind::Video, Some("4K")) => w.min(h) >= 2160,
        _ => false,
    };
    ensure!(enough, "export is smaller than requested");
    let ext = file["ext"].as_str().context("missing export format")?;
    let target = dir.join(format!("export.{ext}"));
    crate::platform::file().write(true).open(path)?.sync_all()?;
    fs::hard_link(path, &target)?;
    fs::remove_file(path)?;
    file["path"] = json!(target);
    Ok(file)
}

fn deliver(job: &Request, dir: &Path, mut report: Value, file: Value) -> Result<Value> {
    report["files"] = json!([file]);
    report["state"] = json!(Stage::Complete);
    report["submitted"] = json!(true);
    if job.out.is_some() {
        report["output_saved"] = json!(false)
    }
    flow::save_result(dir, &mut report);
    if let Some(out) = &job.out {
        let path = Path::new(file["path"].as_str().context("missing local export")?);
        let ext = file["ext"].as_str().context("missing export format")?;
        match catalog::publish(path, out, job.media_id, ext) {
            Ok(dest) => {
                report["output_saved"] = json!(true);
                report["files"][0]["local_path"] = json!(path);
                report["files"][0]["path"] = json!(dest);
            }
            Err(err) => {
                report["output_error"] = json!(format!("{err:#}"));
                report["state"] = json!("delivery_failed");
                report["code"] = json!("delivery_failed");
                report["detail"] =
                    json!("export saved locally, copy the local file to a new destination");
                report["next"] = json!("copy_local_file");
                flow::save_result(dir, &mut report);
                return Err(diagnostics::JobReport(report).into());
            }
        }
        flow::save_result(dir, &mut report);
    }
    Ok(report)
}

pub fn run(b: &mut Browser, input: &Value, submit: bool) -> Result<Value> {
    let job = Request::parse(input)?;
    ensure!(b.project == Some(job.project), "wrong export project");
    let dir = submit.then(|| job.destination()).transpose()?;
    let mut report = job.report();
    let options = menu(b, "open", &report)?;
    let Some(dir) = dir else {
        report["offers"] = options["offers"].clone();
        return Ok(report);
    };
    let offer = job.offer(&options)?;
    report["credits"] = offer["credits"].clone();
    let mut selection = report.clone();
    selection["detail_path"] = options["detail_path"].clone();
    batch::reserve_dir(job.id.context("missing export id")?, None)?;
    let _activity = flow::activity(&dir)?;
    report["state"] = json!(Stage::Preparing);
    flow::save(&dir, &report)?;
    let stage = dir.join("incoming");
    let result = (|| -> Result<Value> {
        fs::create_dir(&stage)?;
        download_path(b, &stage)?;
        b.call(
            "Network.enable",
            json!({"maxResourceBufferSize":8388608,"maxTotalBufferSize":33554432}),
        )?;

        report.as_object_mut().unwrap().remove("submitted");
        report["state"] = json!(Stage::SubmissionUncertain);
        flow::save(&dir, &report)?;
        b.check_before_submit(job.mode == Kind::Video)?;
        ensure!(
            menu(b, "submit", &selection)? == true,
            "export submission uncertain"
        );
        let path = await_download(b, &job, &stage, &report)?;
        store(&job, &path, &dir)
    })();
    match result {
        Ok(file) => {
            let _ = fs::remove_dir(&stage);
            deliver(&job, &dir, report, file)
        }
        Err(e) => {
            let mut stopped = diagnostics::stopped(report, json!({"operation":"upscale"}), &e);
            flow::save_result(&dir, &mut stopped.0);
            Err(stopped.into())
        }
    }
}

#[cfg(test)]
mod tests;
