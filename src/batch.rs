use super::*;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::{net::UnixStream, process::CommandExt};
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
            let job: Job = serde_json::from_value(input.clone())
                .map_err(|_| anyhow::anyhow!("invalid batch job"))?;
            let id = job.id.context("batch row requires a unique id UUID")?;
            ensure!(
                !id.is_nil() && ids.insert(id),
                "duplicate or nil batch row ID"
            );
            ensure!(
                mode != "video" || job.max_credits > 0,
                "credit_guard: video row requires a positive limit"
            );
            reserved_credits = reserved_credits
                .checked_add(job.max_credits)
                .context("credit_guard: batch limit overflow")?;
            ensure!(
                reserved_credits <= request.max_credits,
                "credit_guard: row limits exceed batch cap"
            );
            jobs.push(Row {
                id,
                mode: mode.into(),
                max_credits: job.max_credits,
            });
        }
        let queue = Queue {
            id: request.id,
            fingerprint: format!("{:x}", hash.finalize()),
            jobs,
            reserved_credits,
            max_credits: request.max_credits,
            state: Phase::Ready,
            completed: 0,
        };
        Ok(Self {
            queue,
            inputs: request.jobs,
        })
    }

    fn validate(queue: &Queue, inputs: &[Value]) -> Result<()> {
        let browser = browser::Mode::configured()?;
        let mut outputs = HashSet::new();
        for (index, row) in queue.jobs.iter().enumerate().skip(queue.completed) {
            let (job, _) = crate::parse(&row.mode, inputs[index].clone(), browser)
                .with_context(|| format!("batch row {}", index + 1))?;
            if let Some(path) = job.out.filter(|p| !p.is_dir()) {
                let name = path.file_name().context("invalid batch output file name")?;
                let parent = std::env::current_dir()?
                    .join(&path)
                    .parent()
                    .context("invalid batch output path")?
                    .canonicalize()?;
                ensure!(
                    outputs.insert(parent.join(name)),
                    "duplicate batch output file"
                );
            }
        }
        Ok(())
    }

    fn execute(mut self, notify: &mut Option<UnixStream>) -> Result<Value> {
        let store = Store::open(self.queue.id, true)?;
        let _runner = store.runner()?;
        let root = home()?;
        store.change(&mut self.queue, true, |queue| {
            queue.resume()?;
            if queue.state == Phase::Ready {
                Self::validate(queue, &self.inputs)?;
                let limit = budget();
                for row in &queue.jobs[queue.completed..] {
                    ensure!(
                        row.max_credits <= limit,
                        "credit_guard: row exceeds process budget"
                    );
                    ensure_owner(row.id, None)?;
                    ensure!(
                        !root.join(row.id.to_string()).try_exists()?,
                        "duplicate job id, use status"
                    );
                }
                if paused()? {
                    queue.claim(true)?;
                }
            }
            Ok(())
        })?;
        match self.queue.state {
            Phase::DeliveryFailed => {
                return Err(self.queue.stop("recover the failed row by job id"));
            }
            Phase::Blocked | Phase::CancelRequested | Phase::SubmissionUncertain => {
                return Err(self
                    .queue
                    .stop("batch blocked, inspect job status before proceeding"));
            }
            Phase::Complete | Phase::Cancelled => return Ok(self.queue.report()),
            Phase::Ready => {}
            Phase::Paused => return Err(self.queue.stop(PAUSED)),
            _ => bail!("invalid batch checkpoint"),
        }
        if let Some(channel) = notify.take() {
            acknowledge(channel, self.queue.report())?;
        }
        while let Some(index) = store.change(&mut self.queue, false, |q| {
            let next = q.claim(paused()?)?;
            if let Some(i) = next
                && Store::reserve(q.id, q.jobs[i].id).is_err()
            {
                q.settle(false)?;
                return Ok(None);
            }
            Ok(next)
        })? {
            let row = &self.queue.jobs[index];
            let result = crate::dispatch::row(&row.mode, self.inputs[index].take(), self.queue.id);
            let receipt = match &result {
                Ok(value) => Some(value),
                Err(err) => err.downcast_ref::<diagnostics::JobReport>().map(|r| &r.0),
            };
            let complete = store.change(&mut self.queue, false, |q| q.settle_report(receipt))?;
            if self.queue.state == Phase::DeliveryFailed {
                return Err(self.queue.stop("recover the failed row by job id"));
            }
            if self.queue.state == Phase::Cancelled {
                return Ok(self.queue.report());
            }
            if !complete {
                return Err(self.queue.stop(if paused()? {
                    PAUSED
                } else {
                    "batch row did not complete, inspect job status"
                }));
            }
        }
        match self.queue.state {
            Phase::Paused => Err(self.queue.stop(PAUSED)),
            Phase::Blocked => Err(self.queue.stop("batch row reservation failed")),
            _ => Ok(self.queue.report()),
        }
    }
}

fn start(input: Value) -> Result<Value> {
    let id: Uuid = serde_json::from_value(input["id"].clone())
        .map_err(|_| anyhow::anyhow!("batch requires an ID"))?;
    let (mut client, child_channel) = UnixStream::pair()?;
    client.set_read_timeout(Some(Duration::from_secs(30)))?;
    client.set_write_timeout(Some(Duration::from_secs(30)))?;
    let mut child = Command::new(std::env::current_exe()?)
        .arg("__batch")
        .arg(id.to_string())
        .stdin(OwnedFd::from(child_channel))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    client.write_all(&serde_json::to_vec(&input)?)?;
    client.shutdown(std::net::Shutdown::Write)?;
    let mut ack = String::new();
    BufReader::new(client)
        .read_line(&mut ack)
        .context("batch launch uncertain, check batch status")?;
    let reply: Value =
        serde_json::from_str(&ack).context("batch launch uncertain, check batch status")?;
    if reply["detail"].is_string() {
        return Err(diagnostics::JobReport(reply).into());
    }
    Ok(reply)
}

fn acknowledge(mut channel: UnixStream, reply: Value) -> Result<()> {
    let mut buffer = serde_json::to_vec(&reply)?;
    buffer.push(b'\n');
    channel.write_all(&buffer)?;
    Ok(())
}

fn background(id: &str) -> Result<Value> {
    let socket = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    socket.peer_addr().context("missing batch handoff socket")?;
    let mut channel = Some(socket);
    let result = (|| {
        let input = serde_json::from_reader(BufReader::new(channel.as_ref().unwrap()))?;
        let manifest = Manifest::parse(input)?;
        ensure!(manifest.queue.id.to_string() == id, "batch ID mismatch");
        manifest.execute(&mut channel)
    })();
    if let Some(client) = channel {
        acknowledge(client, crate::response(result))?;
    }
    Ok(Value::Null)
}

fn check_claim(job_id: Uuid, batch_id: Option<Uuid>) -> Result<()> {
    ensure!(
        Store::owner(job_id)? == batch_id,
        "job ID reserved by another batch or missing claim"
    );
    Ok(())
}

pub fn ensure_owner(job_id: Uuid, batch_id: Option<Uuid>) -> Result<()> {
    check_claim(job_id, batch_id)?;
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

pub fn run(args: &[&str], input: Value) -> Result<Value> {
    match args {
        ["batch", "plan"] => {
            let plan = Manifest::parse(input)?;
            Manifest::validate(&plan.queue, &plan.inputs)?;
            let mut report = plan.queue.report();
            report["state"] = json!("planned");
            report["submitted"] = json!(false);
            Ok(report)
        }
        ["batch", "run"] => Manifest::parse(input)?.execute(&mut None),
        ["batch", "start"] => start(input),
        ["__batch", id] => background(id),
        ["batch", "status", id] => Store::open(Uuid::parse_str(id)?, false)?.status(),
        ["batch", "cancel", id] => Store::open(Uuid::parse_str(id)?, false)?.cancel(),
        _ => bail!("expected batch plan, run, start, status ID or cancel ID"),
    }
}
