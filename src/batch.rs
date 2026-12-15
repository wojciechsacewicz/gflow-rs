use super::*;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

mod state;
mod store;
use state::{Phase, Queue, Row};
use store::Store;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: Uuid,
    max_credits: u32,
    jobs: Vec<Value>,
}

struct Manifest {
    queue: Queue,
    inputs: Vec<Value>,
}

impl Manifest {
    fn parse(value: Value) -> Result<Self> {
        let mut hash = Sha256::new();
        hash.update(std::env::current_dir()?.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update(serde_json::to_vec(&value)?);
        let mut request: Request = serde_json::from_value(value)
            .map_err(|_| anyhow::anyhow!("expected batch id, max_credits and jobs"))?;
        ensure!(
            !request.id.is_nil() && !request.jobs.is_empty(),
            "nonempty batch and non-nil ID required"
        );
        let mut ids = HashSet::from([request.id]);
        let mut jobs = Vec::new();
        let mut reserved_credits = 0u32;
        for input in &mut request.jobs {
            let mode = input
                .as_object_mut()
                .and_then(|row| row.remove("mode"))
                .context("missing batch row mode")?;
            let mode = mode.as_str().context("expected image or video")?;
            ensure!(MODES.contains(&mode), "expected image or video");
            let job =
                job::decode(input).with_context(|| format!("batch row {}", jobs.len() + 1))?;
            let id = job.id.context("batch row requires a unique id UUID")?;
            ensure!(
                !id.is_nil() && ids.insert(id),
                "duplicate or nil batch row ID"
            );
            ensure!(
                mode != "video" || job.max_credits > 0,
                "credit_guard: video row requires max_credits or per_video_credits"
            );
            reserved_credits = reserved_credits
                .checked_add(job.max_credits)
                .context("credit_guard: batch limit overflow")?;
            ensure!(
                reserved_credits <= request.max_credits,
                "credit_guard: row limits total {reserved_credits}, batch max_credits is {}, lower row limits",
                request.max_credits
            );
            jobs.push(Row {
                id,
                mode: mode.into(),
                max_credits: job.max_credits,
                count: Some(job.count.unwrap_or(1)),
                project: (!job.project.is_nil()).then_some(job.project),
            });
        }
        let queue = Queue {
            id: request.id,
            digests: None,
            project: None,
            fingerprint: crate::hex_digest(&hash.finalize()),
            jobs,
            reserved_credits,
            max_credits: request.max_credits,
            state: Phase::Ready,
            accepted: Vec::new(),
            completed: 0,
        };
        Ok(Self {
            queue,
            inputs: request.jobs,
        })
    }

    fn validate(queue: &mut Queue, inputs: &[Value]) -> Result<()> {
        let browser = browser::Mode::configured()?;
        let mut outputs = HashSet::new();
        let mut dirs = HashSet::new();
        let mut seen = Default::default();
        let initial = queue.digests.is_none();
        let digests = queue
            .digests
            .get_or_insert_with(|| vec![Vec::new(); inputs.len()]);
        ensure!(digests.len() == inputs.len(), "invalid reference snapshot");
        if initial && inputs.iter().any(|row| row.get("project").is_none()) {
            queue.project = Some(project::previous()?.unwrap_or_default());
        }
        for (index, row) in queue.jobs.iter().enumerate().skip(queue.completed) {
            let (job, _) = crate::parse(&row.mode, inputs[index].clone(), browser)
                .with_context(|| format!("batch row {}", index + 1))?;
            let actual = job
                .validate_files(&mut seen)
                .with_context(|| format!("batch row {}", index + 1))?;
            if initial {
                digests[index] = actual;
            } else {
                ensure!(
                    digests[index] == actual,
                    "batch row {} reference content changed",
                    index + 1
                );
            }
            if job.bound() && job.project.is_nil() {
                let id = queue
                    .project
                    .filter(|p| !p.is_nil())
                    .with_context(|| format!("batch row {} requires a project", index + 1))?;
                job.validate_project(id)
                    .with_context(|| format!("batch row {}", index + 1))?;
            }
            let key = |path: &std::path::Path| -> PathBuf {
                if cfg!(any(target_os = "macos", windows)) {
                    let name = path.to_string_lossy().to_lowercase();
                    #[cfg(target_os = "macos")]
                    let name = {
                        use unicode_normalization::UnicodeNormalization;
                        name.nfc().collect::<String>()
                    };
                    PathBuf::from(name)
                } else {
                    path.to_owned()
                }
            };
            if let Some(path) = job.out {
                let parent = catalog::output_parent(&path)?;
                for dir in parent.ancestors() {
                    ensure!(
                        !outputs.contains(&key(dir)),
                        "batch row {} output directory conflicts with a file",
                        index + 1
                    );
                    dirs.insert(key(dir));
                }
                if !catalog::directory_target(&path) {
                    let file = parent.join(path.file_name().context("missing output name")?);
                    let targets = if row.mode == "image" {
                        catalog::image_targets(&file)
                    } else {
                        vec![file]
                    };
                    for file in targets {
                        ensure!(
                            !dirs.contains(&key(&file)) && outputs.insert(key(&file)),
                            "duplicate batch output file or directory conflict at row {}",
                            index + 1
                        );
                    }
                }
            }
        }
        Ok(())
    }

    fn execute(mut self, notify: &mut Option<io::Stdout>) -> Result<Value> {
        let store = Store::open(self.queue.id, true)?;
        let _runner = store.runner()?;

        store.change(&mut self.queue, true, |queue| {
            queue.resume()?;
            if queue.state == Phase::Ready {
                Self::validate(queue, &self.inputs)?;
                request::require_tools(
                    queue.jobs[queue.completed..]
                        .iter()
                        .any(|row| row.mode == "video"),
                )?;
            }
            Ok(())
        })?;
        match self.queue.state {
            Phase::Partial => {
                return Err(self.queue.stop(
                    "fewer results than requested, inspect files then use batch accept-partial or cancel",
                ));
            }
            Phase::DeliveryFailed => {
                return Err(self.queue.stop("recover the failed row by job id, then rerun batch run with this batch id to continue"));
            }
            Phase::Refused => {
                return Err(self.queue.stop("Flow refused this row, inspect job status"));
            }
            Phase::Blocked => {
                let mut report = store.status_for(None, false)?;
                report["runner_active"] = json!(false);
                report["detail"] = json!("batch blocked, inspect failure or row status");
                return Err(diagnostics::JobReport(report).into());
            }
            Phase::CancelRequested | Phase::SubmissionUncertain => {
                return Err(self
                    .queue
                    .stop("batch blocked, inspect job status before proceeding"));
            }
            Phase::Complete | Phase::Cancelled => return Ok(self.queue.report()),
            Phase::Ready => {}
            _ => bail!("invalid batch checkpoint"),
        }
        if let Some(channel) = notify.take() {
            acknowledge(channel, self.queue.report())?;
        }
        while let Some(index) = store.change(&mut self.queue, false, |q| {
            let next = q.claim()?;
            if let Some(i) = next
                && Store::reserve(q.id, q.jobs[i].id).is_err()
            {
                q.settle(false)?;
                return Ok(None);
            }
            Ok(next)
        })? {
            let row = &self.queue.jobs[index];
            let result = crate::dispatch::row(
                &row.mode,
                self.inputs[index].take(),
                self.queue.id,
                std::mem::take(
                    &mut self
                        .queue
                        .digests
                        .as_mut()
                        .context("missing reference snapshot")?[index],
                ),
            );
            let receipt = match &result {
                Ok(value) => Some(value),
                Err(err) => err.downcast_ref::<diagnostics::JobReport>().map(|r| &r.0),
            };
            let complete = store.change(&mut self.queue, false, |q| {
                if let Err(error) = &result
                    && q.state == Phase::Dispatching
                {
                    let report = if let Some(r) = error.downcast_ref::<diagnostics::JobReport>() {
                        response(Err(diagnostics::JobReport(r.0.clone()).into()))
                    } else {
                        response(Err(anyhow::anyhow!("{error:#}")))
                    };
                    store.record_failure(q.jobs[index].id, &report)?;
                }
                q.settle_report(receipt)
            }).map_err(|error|{
                let Some(row_report)=receipt else{return error};
                let mut report=json!({"id":row_report["id"],"batch_id":self.queue.id,"result":row_report,"status_write_failed":true,"retry":false,"detail":"could not save batch progress, keep this result and do not resubmit","code":"status_write_failed"});
                if row_report["code"]=="flow_security_warning"{report["code"]=json!("flow_security_warning");}
                anyhow::Error::from(diagnostics::JobReport(report))
            })?;
            if let Some(lost) = receipt.filter(|v| v["code"] == "worker_response_lost") {
                let mut report = self.queue.report();
                report
                    .as_object_mut()
                    .unwrap()
                    .extend(lost.as_object().unwrap().clone());
                report["batch_id"] = json!(self.queue.id);
                return Err(diagnostics::JobReport(report).into());
            }
            if receipt.is_some_and(|v| v["code"] == "flow_security_warning")
                || result
                    .as_ref()
                    .is_err_and(|e| security_stop(&format!("{e:#}")))
            {
                let mut report = store.status_for(None, false)?;
                report["code"] = json!("flow_security_warning");
                report["detail"] = json!("Flow security challenge, inspect job status");
                return Err(diagnostics::JobReport(report).into());
            }
            if let Some(saved) = receipt.filter(|r| r["status_write_failed"] == true) {
                let mut report = self.queue.report();
                report["result"] = saved.clone();
                report["status_write_failed"] = json!(true);
                report["code"] = json!("status_write_failed");
                report["detail"] =
                    json!("could not save job status, keep this result and do not resubmit");
                return Err(diagnostics::JobReport(report).into());
            }
            if matches!(self.queue.state, Phase::DeliveryFailed | Phase::Partial) {
                if let Some(partial) = receipt.filter(|v| v["state"] == "partial") {
                    let mut report = self.queue.report();
                    report["next"] = json!("accept_partial_or_cancel");
                    report["partial"] = partial.clone();
                    report["detail"] = json!(
                        "partial result, inspect files then use batch accept-partial or cancel"
                    );
                    return Err(diagnostics::JobReport(report).into());
                }
                return Err(self.queue.stop("recover the failed row by job id, then rerun batch run with this batch id to continue"));
            }
            if self.queue.state == Phase::Cancelled {
                return Ok(self.queue.report());
            }
            if self.queue.state == Phase::Refused {
                return Err(self.queue.stop("Flow refused this row, inspect job status"));
            }
            if self.queue.state == Phase::Blocked {
                let mut report = store.status_for(None, false)?;
                report["detail"] = json!("row failed before submission, inspect failure");
                return Err(diagnostics::JobReport(report).into());
            }
            if !complete {
                return Err(self
                    .queue
                    .stop("batch row did not complete, inspect job status"));
            }
            if self.queue.completed < self.queue.jobs.len() {
                let sample = (Uuid::new_v4().as_u128() as u64) % 1001;
                std::thread::sleep(Duration::from_millis(500 + sample));
            }
        }
        match self.queue.state {
            Phase::Blocked => Err(self.queue.stop("batch row reservation failed")),
            _ => Ok(self.queue.report()),
        }
    }
}

fn start(input: Value) -> Result<Value> {
    let payload = serde_json::to_vec(&input)?;
    ensure!(
        payload.len() <= 8 << 20,
        "normalized batch exceeds 8 MiB, split the batch"
    );
    let id: Uuid = serde_json::from_value(input["id"].clone())
        .map_err(|_| anyhow::anyhow!("batch requires an ID"))?;
    #[cfg(windows)]
    platform::private_stdio()?;
    let mut cmd = Command::new(std::env::current_exe()?);
    platform::background(&mut cmd);
    let mut child = cmd
        .arg("__batch")
        .arg(id.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input_pipe = child.stdin.take().context("missing batch input")?;
    let output = child.stdout.take().context("missing batch output")?;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut line = String::new();
        let reply = BufReader::new(output).read_line(&mut line).map(|_| line);
        let _ = tx.send(reply);
        let _ = child.wait();
    });

    let acknowledgement = (|| -> Result<Value> {
        input_pipe.write_all(&payload)?;
        drop(input_pipe);
        let ack = rx.recv_timeout(Duration::from_secs(30))??;
        Ok(serde_json::from_str(&ack)?)
    })();
    let reply = acknowledgement.map_err(|_| {
        diagnostics::JobReport(json!({
            "id":id,"batch_id":id,"code":"launch_uncertain",
            "detail":"batch launch uncertain, check batch status",
            "command":format!("gflow-rs batch status {id}"),"retry":false
        }))
    })?;
    if reply["detail"].is_string() {
        let mut reply = reply;
        reply["batch_id"] = json!(id);
        return Err(diagnostics::JobReport(reply).into());
    }
    Ok(reply)
}

fn acknowledge(mut channel: io::Stdout, reply: Value) -> Result<()> {
    let mut buffer = serde_json::to_vec(&reply)?;
    buffer.push(b'\n');
    channel.write_all(&buffer)?;
    channel.flush()?;
    Ok(())
}

pub fn background(id: &str) -> Result<Value> {
    let mut channel = Some(io::stdout());
    let result = (|| {
        let input = serde_json::from_reader(io::stdin().lock().take((8 << 20) + 1))?;
        let manifest = Manifest::parse(input)?;
        ensure!(manifest.queue.id.to_string() == id, "batch ID mismatch");
        manifest.execute(&mut channel)
    })();
    if let Some(client) = channel {
        acknowledge(client, crate::response(result))?;
    }
    Ok(Value::Null)
}

pub fn emergency_dir(id: Uuid) -> Result<Option<PathBuf>> {
    let Some(owner) = Store::owner(id)? else {
        return Ok(None);
    };
    Ok(Some(
        home()?
            .join("batches")
            .join(owner.to_string())
            .join(id.to_string()),
    ))
}

pub struct Generation {
    pub report: Option<Value>,
    pub digest: Value,
}

impl Generation {
    pub fn read(dir: &std::path::Path, id: Uuid) -> Result<Self> {
        let backup = emergency_dir(id)?
            .map(|p| p.join("status.json"))
            .filter(|p| p.is_file());
        let bytes = match fs::read(
            backup
                .as_ref()
                .cloned()
                .unwrap_or_else(|| dir.join("status.json")),
        ) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    report: None,
                    digest: Value::Null,
                });
            }
            Err(e) => return Err(e.into()),
        };
        let report = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .filter(|v| v["state"].as_str().is_some_and(|s| !s.is_empty()));
        if let Some(v) = &report {
            ensure!(
                v.get("id").is_none_or(|value| *value == id.to_string()),
                "invalid original receipt"
            );
        }
        if backup.is_some() {
            ensure!(
                report
                    .as_ref()
                    .is_some_and(|r| r["id"] == json!(id) && r["status_write_failed"] == true),
                "invalid emergency receipt"
            );
        }
        Ok(Self {
            report,
            digest: json!(crate::hex_digest(&Sha256::digest(&bytes))),
        })
    }

    pub fn warning(&self) -> Option<&'static str> {
        if self.digest.is_null() {
            Some("generation_missing")
        } else if self.report.as_ref().is_none_or(|r| r.get("id").is_none()) {
            Some("generation_damaged")
        } else {
            None
        }
    }
}

pub fn default_project(id: Uuid) -> Result<Option<Uuid>> {
    let project = Store::open(id, false)?
        .metadata()?
        .project
        .context("missing batch project binding")?;
    Ok((!project.is_nil()).then_some(project))
}

pub fn is_automatic_single(id: Uuid) -> Result<bool> {
    let store = Store::open(id, false)?;
    let q = store.metadata()?;
    Ok(q.jobs.len() == 1 && q.jobs[0].project.is_none() && row_id(q.jobs[0].id, 0) == id)
}

pub fn bind_project(id: Uuid, expected: Uuid, project: Uuid) -> Result<()> {
    Store::open(id, false)?.change_project(expected, project)
}

fn active(id: Uuid) -> Result<bool> {
    let path = home()?.join(id.to_string()).join("active");
    if !path.try_exists()? {
        return Ok(false);
    }
    match platform::file().write(true).open(path)?.try_lock() {
        Ok(_) => Ok(false),
        Err(fs::TryLockError::WouldBlock) => Ok(true),
        Err(e) => Err(e.into()),
    }
}

fn receipt(id: Uuid) -> Result<Option<Value>> {
    let dir = home()?.join(id.to_string());
    let delivery = dir.join("delivery/status.json");
    let has_delivery = delivery.try_exists().unwrap_or(true);
    let generation = Generation::read(&dir, id)?;
    let warning = generation.warning();
    let mut report = generation.report.unwrap_or(Value::Null);
    if warning == Some("generation_damaged")
        && (report["state"] != "submission_uncertain" || has_delivery)
    {
        report = json!({"id":id,"state":"submission_uncertain","submitted":null,"retry":false,"generation_damaged":true});
    }
    if report["state"] == "partial" && catalog::reconcile_partial(id, &mut report).is_err() {
        report["next"] = json!("inspect_flow");
        report["retry"] = json!(false);
        report["catalog_damaged"] = json!(true);
    }
    if report["detail"].as_str().is_some_and(security_stop) {
        report["code"] = json!("flow_security_warning");
        report["next"] = json!("inspect_flow");
    }
    if has_delivery
        && !active(id)?
        && (report.is_null()
            || matches!(
                report["state"].as_str(),
                Some(
                    "complete"
                        | "delivery_failed"
                        | "partial"
                        | "submission_uncertain"
                        | "remote_started"
                        | "download_pending"
                )
            ))
    {
        let recovered = fs::read(delivery)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        let Some(recovered) = recovered.filter(|r| {
            r.get("generation_digest") == Some(&generation.digest)
                && catalog::check_recovery(id, &report, r).is_ok()
        }) else {
            if report.is_null() {
                report = json!({"id":id,"state":"submission_uncertain","submitted":null,"generation_missing":true});
            }
            report["delivery_damaged"] = json!(true);
            report["retry"] = json!(false);
            if report["code"] != "flow_security_warning" {
                report["next"] = json!("recover");
            }
            return Ok(Some(report));
        };
        if let Some(flag) = warning {
            report = json!({"id":id,"project":recovered["project"],"state":"submission_uncertain","submitted":null,"retry":false,"files":recovered["files"],"delivery":recovered});
            report[flag] = json!(true);
        } else {
            ensure!(report["id"] == id.to_string(), "invalid original receipt");
            report["generation"] = report.clone();
            report["generation_state"] = report["state"].take();
            report["state"] = recovered["state"].clone();
            report["files"] = recovered["files"].clone();
            report["project"] = recovered["project"].clone();
            report["delivery"] = recovered;
            report["recovered"] = json!(true);
            for key in [
                "next",
                "detail",
                "code",
                "status_write_failed",
                "missing_ids",
                "missing",
                "delivered",
            ] {
                report.as_object_mut().unwrap().remove(key);
            }
            if report["state"] == "partial" {
                for key in ["requested", "delivered", "missing", "code"] {
                    report[key] = report["delivery"][key].clone();
                }
            }
        }
    }
    if report["status_write_failed"] == true && report["code"] != "flow_security_warning" {
        report["code"] = json!("status_write_failed");
        report["next"] = json!("recover");
    }
    if report["generation"]["code"] == "flow_security_warning" {
        report["code"] = json!("flow_security_warning");
        report["next"] = json!("inspect_flow");
        report["retry"] = json!(false);
    }
    Ok((!report.is_null()).then_some(report))
}

pub fn job_status(id: Uuid, progress: bool) -> Result<Value> {
    if let Some(mut report) = receipt(id)? {
        if progress {
            report
                .as_object_mut()
                .context("invalid receipt")?
                .retain(|key, _| {
                    matches!(
                        key.as_str(),
                        "id" | "state"
                            | "submitted"
                            | "code"
                            | "next"
                            | "retry"
                            | "delivered"
                            | "requested"
                            | "missing"
                            | "status_write_failed"
                            | "delivery_damaged"
                            | "generation_missing"
                            | "generation_damaged"
                    )
                });
            report["progress_only"] = json!(true);
        } else if report["files"].is_array() {
            catalog::check_paths(id, &mut report);
        }
        if matches!(
            report["state"].as_str(),
            Some("preparing" | "submission_uncertain" | "remote_started" | "download_pending")
        ) {
            let active = active(id)?;
            report["active"] = json!(active);
            report["next"] = json!(if active {
                "wait"
            } else if report["delivery_damaged"] == true
                && report["code"] != "flow_security_warning"
            {
                "recover"
            } else {
                "inspect_flow"
            });
        }
        return Ok(report);
    }
    let owner = match Store::owner(id)?.or(Store::queued_owner(id)?) {
        Some(owner) => owner,
        None => {
            let _ = Store::migrate();
            match Store::queued_owner(id)? {
                Some(id) => id,
                None => fs::read(Store::claim_path(id)?.with_extension("cancelled"))
                    .ok()
                    .and_then(|b| Uuid::from_slice(&b).ok())
                    .unwrap_or_else(|| row_id(id, 0)),
            }
        }
    };
    let batch = Store::open(owner, false)
        .context("job not found")?
        .status_for(Some(id), progress)?;
    let mut row = batch["jobs"].get(0).context("job not found")?.clone();
    if progress {
        row["progress_only"] = json!(true);
    }
    row["batch_id"] = json!(owner);
    row["batch_state"] = batch["state"].clone();
    if row["state"] == "queued" && batch["runner_active"] == false {
        if batch["state"] == "ready" {
            row["next"] = json!("resume_batch");
            row["command"] = json!("gflow-rs batch run");
        } else {
            if batch["current_job"] != row["id"] {
                row["blocked_by"] = batch["current_job"].clone();
            }
            row["next"] = json!("inspect_batch");
            row["command"] = json!(format!("gflow-rs batch status {owner}"));
        }
    }
    if matches!(
        row["state"].as_str(),
        Some("dispatching" | "queued" | "submitting")
    ) && batch["runner_active"] == true
    {
        row["active"] = json!(true);
        row["next"] = json!("wait");
    }
    row["runner_active"] = batch["runner_active"].clone();
    row["retry"] = json!(false);
    if batch["failure"]["id"] == id.to_string() {
        row["failure"] = batch["failure"].clone();
        row["next"] = batch["failure"]["next"].clone();
        row["state"] = json!("failed_before_submit");
        row["submitted"] = json!(false);
    }
    Ok(row)
}

pub fn check_media(id: Uuid, mode: &str, project: Uuid, count: u8) -> Result<()> {
    if let Some(owner) = Store::owner(id)? {
        let q = Store::open(owner, false)?.metadata()?;
        let row = q
            .jobs
            .iter()
            .find(|r| r.id == id)
            .context("missing batch row")?;
        ensure!(
            q.id == owner
                && row.mode == mode
                && row.project.or(q.project).is_none_or(|p| p == project)
                && row.count.is_none_or(|n| n == count),
            "media catalog does not match batch row"
        );
    }
    Ok(())
}

pub fn recovered(id: Uuid) -> Result<()> {
    if let Some(owner) = Store::owner(id)? {
        Store::open(owner, false)?.recovered(id)?;
    }
    Ok(())
}

fn check_claim(job_id: Uuid, batch_id: Option<Uuid>) -> Result<()> {
    ensure!(
        Store::owner(job_id)? == batch_id,
        "job ID reserved by another batch or missing claim"
    );
    Ok(())
}

pub fn migrate() -> Result<()> {
    Store::migrate()
}

pub fn available(id: Uuid, owner: Option<Uuid>) -> Result<()> {
    ensure!(
        Store::owner(id)?.is_none()
            && Store::queued_owner(id)?.is_none_or(|other| Some(other) == owner),
        "job ID reserved by a batch"
    );
    ensure!(
        !home()?.join(id.to_string()).try_exists()?,
        "duplicate job id, use status"
    );
    Ok(())
}

pub fn reserve_dir(id: Uuid, owner: Option<Uuid>) -> Result<PathBuf> {
    let _index = Store::index_lock()?;
    ensure_owner(id, owner)?;
    let dir = home()?.join(id.to_string());
    platform::directory()
        .create(&dir)
        .context("could not reserve job id")?;
    platform::sync_dir(dir.parent().unwrap())?;
    Ok(dir)
}

pub fn ensure_owner(job_id: Uuid, batch_id: Option<Uuid>) -> Result<()> {
    check_claim(job_id, batch_id)?;
    ensure!(
        Store::queued_owner(job_id)?.is_none_or(|q| Some(q) == batch_id),
        "job ID reserved by a batch"
    );
    if let Some(id) = batch_id {
        Store::open(id, false)?.ensure_dispatching()?;
    }
    Ok(())
}

pub fn before_submit(job_id: Uuid, batch_id: Option<Uuid>) -> Result<()> {
    check_claim(job_id, batch_id)?;
    if let Some(batch_id) = batch_id {
        Store::open(batch_id, false)?.before_submit(job_id)?;
    }
    Ok(())
}

fn row_id(batch: Uuid, index: usize) -> Uuid {
    let digest = Sha256::new()
        .chain_update(batch.as_bytes())
        .chain_update((index as u64).to_be_bytes())
        .finalize();
    uuid::Builder::from_custom_bytes(digest[..16].try_into().unwrap()).into_uuid()
}

fn defaults(input: &mut Value) -> Result<()> {
    let id = request::ensure_id(input)?;
    let mut total = 0u32;
    let per_video = input
        .as_object_mut()
        .unwrap()
        .remove("per_video_credits")
        .map(|v| request::credits(&v, "per_video_credits"))
        .transpose()?;
    ensure!(
        per_video != Some(0),
        "credit_guard: per_video_credits must be positive"
    );
    let jobs = input["jobs"].as_array_mut().context("expected jobs")?;
    for (index, row) in jobs.iter_mut().enumerate() {
        let kind = row["mode"]
            .as_str()
            .with_context(|| format!("batch row {}.mode must be image or video", index + 1))?
            .to_owned();
        ensure!(
            MODES.contains(&kind.as_str()),
            "batch row {}.mode must be image or video",
            index + 1
        );
        if kind == "video"
            && row.get("max_credits").is_none()
            && let Some(cap) = per_video
        {
            row["max_credits"] = json!(cap);
        }
        request::generation(&kind, row).with_context(|| format!("batch row {}", index + 1))?;
        if row.get("id").is_none() {
            row["id"] = json!(row_id(id, index));
        }
        let limit: u32 =
            request::credits(row.get("max_credits").unwrap_or(&json!(0)), "max_credits")?;
        total = total
            .checked_add(limit)
            .context("credit_guard: batch limit overflow")?;
    }
    if total > 0
        && let Some(cap) = request::configured_budget()?
    {
        ensure!(
            total <= cap,
            "credit_guard: row limits total {total}, GFLOW_RS_VIDEO_BUDGET is {cap}, set a smaller per_video_credits or individual max_credits"
        );
    }
    if let Some(cap) = input.get("max_credits") {
        request::credits(cap, "max_credits")?;
    } else {
        input["max_credits"] = json!(total);
    }
    Ok(())
}

pub fn single(kind: &str, mut input: Value) -> Result<Value> {
    ensure!(input.get("mode").is_none(), "unexpected mode");
    input["mode"] = json!(kind);
    let id = request::ensure_id(&mut input)?;
    let mut manifest = json!({"id":row_id(id,0),"jobs":[input]});
    defaults(&mut manifest)?;
    let batch = start(manifest).map_err(|err| {
        let mut report = response(Err(err));
        report["id"] = json!(id);
        report["batch_id"] = json!(row_id(id, 0));
        report["command"] = json!(format!("gflow-rs status {id}"));
        diagnostics::JobReport(report)
    })?;
    Ok(
        json!({"id":id,"batch_id":batch["id"],"command":format!("gflow-rs status {id}"),"state":batch["state"],"retry":false}),
    )
}

pub fn run(args: &[&str], mut input: Value) -> Result<Value> {
    if matches!(args, ["batch", "plan" | "run" | "start"]) {
        defaults(&mut input)?;
    }
    match args {
        ["batch", "plan"] => {
            let mut plan = Manifest::parse(input)?;
            Store::load_plan(&mut plan.queue)?;
            plan.queue.available()?;
            Manifest::validate(&mut plan.queue, &plan.inputs)?;
            let mut report = plan.queue.report();
            report["missing_requirements"] = json!(request::missing(
                plan.queue.jobs[plan.queue.completed..]
                    .iter()
                    .any(|row| row.mode == "video")
            ));
            report["requires_live_check"] = json!(true);
            report["validated"] = json!(report["missing_requirements"] == json!([]));
            report["state"] = json!("planned");
            report["submitted"] = json!(false);
            Ok(report)
        }
        ["batch", "run"] => Manifest::parse(input)?.execute(&mut None),
        ["batch", "start"] => start(input),
        ["batch", "status", id] => {
            Store::open(Uuid::parse_str(id)?, false)?.status_for(None, false)
        }
        ["batch", "accept-partial", id] => {
            Store::open(Uuid::parse_str(id)?, false)?.accept_partial()
        }
        ["batch", "cancel", id] => Store::open(Uuid::parse_str(id)?, false)?.cancel(),
        _ => bail!("expected batch plan, run, start, status ID, accept-partial ID or cancel ID"),
    }
}
