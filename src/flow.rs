use super::*;
use browser::Browser;
use std::{io::Write, path::Path, time::Instant};

pub fn escape(b: &mut Browser) -> Result<()> {
    for kind in ["keyDown", "keyUp"] {
        b.call(
            "Input.dispatchKeyEvent",
            json!({"type":kind,"key":"Escape","code":"Escape","windowsVirtualKeyCode":27}),
        )?;
    }
    Ok(())
}
pub fn close_settings(b: &mut Browser) -> Result<()> {
    b.action("closed", &json!({"project":b.project}))?;
    Ok(())
}
pub(crate) fn save(dir: &Path, v: &Value) -> Result<()> {
    let path = dir.join("pending");
    let mut file = crate::platform::file()
        .write(true)
        .truncate(true)
        .create(true)
        .open(&path)?;
    file.write_all(&serde_json::to_vec(v)?)?;
    file.sync_all()?;
    fs::rename(path, dir.join("status.json"))?;
    crate::platform::sync_dir(dir)?;
    Ok(())
}

pub(crate) fn save_result(dir: &Path, report: &mut Value) {
    if save(dir, report).is_err() {
        report["status_write_failed"] = json!(true);
        report["retry"] = json!(false);
        if let Some(id) = report["id"].as_str().and_then(|s| Uuid::parse_str(s).ok())
            && let Ok(Some(folder)) = batch::emergency_dir(id)
            && platform::directory().create(&folder).is_ok()
            && save(&folder, report).is_ok()
        {
            let _ = platform::sync_dir(folder.parent().unwrap());
        }
    }
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    Preparing,
    SubmissionUncertain,
}

pub fn activity(dir: &Path) -> Result<fs::File> {
    let file = platform::file()
        .create_new(true)
        .write(true)
        .open(dir.join("active"))?;
    file.lock()?;
    Ok(file)
}

struct Reservation {
    dir: PathBuf,
    _activity: fs::File,
    id: Uuid,
    batch_id: Option<Uuid>,
    project: Uuid,
    mode: browser::Mode,
    credits: u64,
    stage: Stage,
}

impl Reservation {
    fn new(job: &Job, mode: browser::Mode, credits: u64) -> Result<Self> {
        ensure!(credits <= u64::from(job.max_credits), "credit_guard");
        let id = job.id.context("submission requires a unique id UUID")?;
        let dir = batch::reserve_dir(id, job.batch_id)?;
        let activity = activity(&dir)?;
        let state = Self {
            _activity: activity,
            dir,
            id,
            batch_id: job.batch_id,
            project: job.project,
            mode,
            credits,
            stage: Stage::Preparing,
        };
        save(&state.dir, &state.report())?;
        let latest = home()?.join("last-job");
        platform::directory().recursive(true).create(&latest)?;
        save(&latest, &json!({"id":id}))?;
        Ok(state)
    }
    fn report(&self) -> Value {
        let mut v = json!({"id":self.id,"project":self.project,"browser_mode":self.mode,
            "state":self.stage,"credits":self.credits,"retry":false});
        if matches!(self.stage, Stage::Preparing) {
            v["submitted"] = json!(false);
        }
        v
    }
    fn submit(&mut self, b: &mut Browser, plan: &Value, bound: &Value, diag: &Value) -> Result<()> {
        ensure!(matches!(self.stage, Stage::Preparing), "already submitted");

        assets::verify(b, bound)?;
        b.action("confirm", plan)?;
        b.check_before_submit(plan["mode"] == "video")?;
        batch::before_submit(self.id, self.batch_id)?;
        self.stage = Stage::SubmissionUncertain;
        let mut report = self.report();
        report["diagnostics"] = diag.clone();
        save(&self.dir, &report)?;
        let point = b.action("confirm", plan)?;
        b.check_before_submit(plan["mode"] == "video")?;
        b.click_box(&point)?;
        Ok(())
    }
}

pub fn execute(
    b: &mut Browser,
    job: Job,
    mut plan: Value,
    submit: bool,
    start: Instant,
) -> Result<Value> {
    let mut diag = json!({"browser_ready_ms":start.elapsed().as_millis(),"phase":"settings"});
    let check = b.action("settings", &plan)?;
    diag["settings_ms"] = json!(start.elapsed().as_millis());
    plan["credits"] = check["credits"].clone();
    plan["settings_checked"] = json!(true);
    if !submit {
        close_settings(b)?;
        return Ok(plan);
    }
    let credits = check["credits"].as_u64().context("credit_guard")?;
    let mut state = Reservation::new(&job, b.mode, credits)?;
    diag["phase"] = json!("preparing");
    let result = (|| -> Result<Value> {
        close_settings(b)?;
        b.jitter(50, 120);
        b.action("focus", &plan)?;
        b.jitter(40, 100);
        b.call("Input.insertText", json!({"text":job.prompt}))?;
        let bound = assets::attach(b, &job, &state.dir)?;
        let before = b.action("grid", &json!({"project":job.project,"baseline":true}))?;
        b.call(
            "Network.enable",
            json!({"maxResourceBufferSize":8388608,"maxTotalBufferSize":33554432}),
        )?;
        let has_attachments = !job.refs.is_empty()
            || !job.frames.is_empty()
            || !job.ref_ids.is_empty()
            || !job.frame_ids.is_empty()
            || !job.characters.is_empty();
        if has_attachments {
            let final_check = b.action("settings", &plan)?;
            ensure!(final_check["credits"] == credits, "credit_guard");
            close_settings(b)?;
        }
        plan["prompt"] = json!(job.prompt);
        b.action("submit", &plan)?;
        b.jitter(60, 150);
        diag["phase"] = json!("submit");
        diag["before_click_ms"] = json!(start.elapsed().as_millis());
        let grid = b.watch_grid(job.project, job.duration.is_some())?;
        state.submit(b, &plan, &bound, &diag)?;
        diag["phase"] = json!("result");
        let outcome = media::collect(b, &job, &state.dir, &before, &mut diag, &grid);
        diag["submit_requests_seen"] = json!(b.submit_requests);
        outcome
    })();
    diag["elapsed_ms"] = json!(start.elapsed().as_millis());
    match result {
        Ok(mut v) => {
            diag["phase"] = json!("done");
            catalog::result_counts(&mut v, job.count.unwrap());
            v["browser_mode"] = json!(b.mode);
            v["diagnostics"] = diag;
            v["project"] = json!(job.project);
            v["credits"] = json!(credits);
            v["submitted"] = json!(true);
            save_result(&state.dir, &mut v);
            if v["state"] == "complete"
                && let Some(fields) = v.as_object_mut()
            {
                fields.remove("diagnostics");
            }
            Ok(v)
        }
        Err(e) => {
            let mut report = diagnostics::stopped(state.report(), diag, &e);
            save_result(&state.dir, &mut report.0);
            Err(report.into())
        }
    }
}

#[test]
#[ignore = "real Chrome on loopback only"]
fn rejects_draft_changed_while_waiting_for_submit() -> Result<()> {
    let id = Uuid::new_v4();
    let page = r#"<button class="settings-trigger-button">Options</button>
    <div id="draft" contenteditable="true">blue</div>
    <button id="submitJob" disabled><mat-icon>arrow_forward</mat-icon></button>"#;
    let (mut b, _) = browser::serve_test_page(page.into(), id, browser::Mode::Headless)?;
    let data = json!({"project":id,"prompt":"blue","refs":0,"frames":0});
    b.eval("setTimeout(()=>{draft.innerText='red'; submitJob.disabled=false},150);true")?;
    let error = b.action("submit", &data).unwrap_err();
    ensure!(
        error.to_string().contains("prompt or references changed"),
        "{error}"
    );
    b.eval("draft.innerText='blue';true")?;
    ensure!(
        b.action("submit", &data)?["x"].is_number(),
        "button unavailable"
    );
    Ok(())
}

#[test]
#[ignore = "real Chrome on loopback only"]
fn multiline_draft_preserves_paragraphs_and_rejects_edits() -> Result<()> {
    let id = Uuid::new_v4();
    let page = r#"<button class="settings-trigger-button">Options</button>
    <div id="draft" contenteditable="true"><p>first</p><p><br></p><p>last</p></div>
    <button><mat-icon>arrow_forward</mat-icon></button>"#;
    let (mut b, _) = browser::serve_test_page(page.into(), id, browser::Mode::Headless)?;
    let data = json!({"project":id,"prompt":"first\n\nlast","refs":0,"frames":0});
    b.action("submit", &data)?;
    b.eval("draft.innerHTML='';draft.focus();true")?;
    b.call("Input.insertText", json!({"text":data["prompt"]}))?;
    b.action("confirm", &data)?;
    b.eval("draft.innerHTML='first<br><br>last';true")?;
    b.action("confirm", &data)?;
    b.eval("draft.innerHTML='first<br>last';true")?;
    assert!(b.action("confirm", &data).is_err());
    b.eval("draft.innerHTML='first<br><br>lost';true")?;
    assert!(b.action("submit", &data).is_err());
    Ok(())
}
