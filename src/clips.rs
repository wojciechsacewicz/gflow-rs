use super::*;
use browser::Browser;
use std::{
    path::Path,
    time::{Duration, Instant},
};

mod guard;
mod records;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Edit,
    Extend(u8),
}

impl Operation {
    fn rpc(self) -> &'static str {
        match self {
            Self::Edit => "jIps6",
            Self::Extend(_) => "fZytfe",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    project: Uuid,
    media_id: Uuid,
    prompt: String,
    id: Option<Uuid>,
    duration: Option<u8>,
    #[serde(default)]
    max_credits: u32,
}

fn validated(action: &str, input: &Value) -> Result<(Request, Operation)> {
    let mut req: Request = serde_json::from_value(input.clone())
        .map_err(|_| anyhow::anyhow!("invalid clip fields"))?;
    ensure!(
        !req.project.is_nil()
            && !req.media_id.is_nil()
            && req.project != req.media_id
            && !req.id.is_some_and(|id| id.is_nil()),
        "invalid project, clip or job ID"
    );
    ensure!(
        !req.prompt.trim().is_empty() && req.prompt.len() <= 32000,
        "invalid clip prompt"
    );
    let operation = match action {
        "edit" => {
            ensure!(req.duration.is_none(), "clip edit keeps source duration");
            Operation::Edit
        }
        "extend" => {
            let duration = *req.duration.get_or_insert(4);
            ensure!(
                (3..=10).contains(&duration),
                "extend requires 3 to 10 seconds"
            );
            Operation::Extend(duration)
        }
        _ => bail!("unknown clip action"),
    };
    Ok((req, operation))
}

pub fn plan(action: &str, input: &Value) -> Result<Value> {
    let (request, operation) = validated(action, input)?;
    if let Some(id) = request.id {
        batch::available(id, None)?;
    }
    let mut missing = request::missing(true);
    if request.max_credits == 0 {
        missing.push("max_credits");
    }
    let model = match operation {
        Operation::Edit => "Omni 1.2 Flash",
        Operation::Extend(_) => "Omni Extend",
    };
    let mut plan = json!({"validated":missing.is_empty(),"missing_requirements":missing,"requires_live_check":true,"action":action,"model":model,"project":request.project,"media_id":request.media_id,
        "duration":request.duration,"max_credits":request.max_credits,"submitted":false});
    if request.max_credits == 0 {
        plan["next"] = json!("set_max_credits");
    }
    Ok(plan)
}

fn editor(browser: &mut Browser, step: &str, data: &Value) -> Result<Value> {
    let result = browser.eval(&format!(
        "({})({},{},{})",
        include_str!("clips/editor.js"),
        json!(step),
        data,
        include_str!("credits.js")
    ))?;
    if let Some(message) = result["error"].as_str() {
        bail!("clip editor: {message}")
    }
    Ok(result)
}

pub fn run(browser: &mut Browser, action: &str, input: &Value, submit: bool) -> Result<Value> {
    let (req, operation) = validated(action, input)?;
    ensure!(browser.project == Some(req.project), "wrong project");
    if submit {
        ensure!(req.id.is_some() && req.max_credits > 0, "credit_guard");
    }
    let mut guard = guard::Guard::locked(&req, operation);
    let hold = guard.clone();
    browser.guard_requests(move |request| hold.allows(request));
    browser.call("Fetch.enable",json!({"patterns":[{"urlPattern":"https://flow.google.com/*/batchexecute*","requestStage":"Request"}]}))?;
    browser.call(
        "Network.enable",
        json!({"maxResourceBufferSize":8388608,"maxTotalBufferSize":33554432}),
    )?;
    browser.begin_capture();
    let navigation=browser.call("Page.navigate",json!({"url":format!("https://flow.google.com/project/{}/edit/{}",req.project,req.media_id)}))?;
    ensure!(
        navigation["errorText"].is_null(),
        "clip editor navigation failed"
    );
    let workflow = records::source(browser, &req)?;
    let mut data = plan(action, input)?;
    editor(browser, "focus", &data)?;
    if submit {
        browser.call("Input.insertText", json!({"text":req.prompt}))?;
        data["prompt"] = json!(req.prompt);
    } else {
        data["prompt"] = json!("");
    }
    let quote = editor(browser, "price", &data)?;
    let credits = quote["credits"].as_u64().context("credit_guard")?;
    data["credits"] = json!(credits);
    if operation != Operation::Edit {
        flow::escape(browser)?;
    }
    if !submit {
        browser.check_before_submit(true)?;
        data.as_object_mut().unwrap().remove("prompt");
        data["source_workflow_id"] = json!(workflow);
        data["settings_checked"] = json!(true);
        return Ok(data);
    }
    ensure!(credits <= u64::from(req.max_credits), "credit_guard");
    let id = req.id.context("missing clip job ID")?;
    browser.check_before_submit(true)?;
    let point = editor(browser, "target", &data)?;

    let dir = batch::reserve_dir(id, None)?;
    let _activity = flow::activity(&dir)?;
    let mut report = json!({"id":id,"project":req.project,"source_media_id":req.media_id,"source_workflow_id":workflow,"action":action,
        "state":"submission_uncertain","retry":false,"credits":credits,"browser_mode":browser.mode});
    flow::save(&dir, &report)?;
    let released = guard.authorize(workflow);
    browser.guard_requests(move |request| guard.allows(request));
    let mut diag = json!({"phase":"submit"});
    let pending = Pending {
        operation,
        id,
        source_workflow: workflow,
        dir: &dir,
        released,
        request: &req,
    };
    let result = (|| -> Result<()> {
        browser.check_before_submit(true)?;
        for event in ["mousePressed", "mouseReleased"] {
            browser.call(
                "Input.dispatchMouseEvent",
                json!({"type":event,"button":"left","clickCount":1,"x":point["x"],"y":point["y"]}),
            )?;
        }
        diag["phase"] = json!("result");
        pending.finish(browser, &mut report, &mut diag)
    })();
    diag["submit_requests_seen"] = json!(browser.submit_requests);
    match result {
        Ok(()) => {
            diag["phase"] = json!("done");
            report["diagnostics"] = diag;
            report["submitted"] = json!(true);
            flow::save_result(&dir, &mut report);
            Ok(report)
        }
        Err(error) => {
            let mut failed = diagnostics::stopped(report, diag, &error);
            flow::save_result(&dir, &mut failed.0);
            Err(failed.into())
        }
    }
}

struct Pending<'a> {
    operation: Operation,
    id: Uuid,
    source_workflow: Uuid,
    dir: &'a Path,
    released: guard::Release,
    request: &'a Request,
}

impl Pending<'_> {
    fn finish(&self, browser: &mut Browser, report: &mut Value, diag: &mut Value) -> Result<()> {
        let started = Instant::now();
        let mut state = records::Progress::AwaitingAcceptance;
        while started.elapsed() < Duration::from_secs(600) {
            browser.await_reply(Duration::from_secs(1))?;
            if self.released.get().is_none() && started.elapsed() > Duration::from_secs(15) {
                bail!("no matching clip submission observed, review Flow")
            }
            if browser.eval("!!document.querySelector('iframe[src*=\"recaptcha/api2/bframe\"]')")?
                == true
            {
                bail!("security challenge")
            }
            let frames = records::replies(browser, diag, state.accepted())?;
            if frames.is_empty() {
                continue;
            }
            let aspect = self
                .released
                .get()
                .context("unconfirmed clip target")?
                .ratio();
            for frame in frames {
                let previous = state.accepted();
                state = state.advance(&frame, self)?;
                if let Some(result) = state.record()
                    && (!previous || state.done())
                {
                    catalog::record_clip(self.dir, self.id, self.request.project, aspect, result)?;
                    report["media_id"] = json!(result.media_id);
                    report["workflow_id"] = json!(result.workflow_id);
                    report["state"] = json!("remote_started");
                    flow::save(self.dir, report)?;
                }
            }
            if let records::Progress::Finished { asset, url } = state {
                diag["phase"] = json!("download");
                diag["evidence"] = json!("identified");
                diag["media_ids"] = json!([asset.media_id]);
                report["state"] = json!("download_pending");
                flow::save(self.dir, report)?;
                let target = self.dir.join(format!("{}.part", asset.media_id));
                let mut file = media::download(
                    url.as_deref()
                        .context("clip ready, use recover for download")?,
                    &target,
                    aspect,
                    true,
                    asset.bytes,
                )?;
                file["media_id"] = json!(asset.media_id);
                file["workflow_id"] = json!(asset.workflow_id);
                report["files"] = json!([file]);
                report["state"] = json!("complete");
                return Ok(());
            }
        }
        bail!("timed out waiting for clip, check Flow before retrying")
    }
}
