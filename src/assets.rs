use crate::{Job, PAUSED, browser::Browser, flow, home, paused};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use uuid::Uuid;

mod upload;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    project: Uuid,
    id: Uuid,
    path: PathBuf,
}

impl Request {
    fn parse(input: &Value) -> Result<Self> {
        let request: Self = serde_json::from_value(input.clone())
            .map_err(|_| anyhow::anyhow!("expected upload id, project and path"))?;
        ensure!(
            !request.project.is_nil() && !request.id.is_nil(),
            "upload requires project and job UUIDs"
        );
        ensure!(
            !home()?.join(request.id.to_string()).try_exists()?,
            "duplicate job id, use status"
        );
        Ok(request)
    }
}

pub fn validate_upload(input: &Value) -> Result<()> {
    let request = Request::parse(input)?;
    upload::preflight(&request.path)
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum UploadState {
    UploadUncertain,
    Uploaded { media_id: Uuid },
}

pub fn upload(b: &mut Browser, input: &Value) -> Result<Value> {
    ensure!(!paused()?, "{PAUSED}");
    let request = Request::parse(input)?;
    ensure!(b.project == Some(request.project), "wrong project");
    let image = upload::Image::read(&request.path)?;
    let dir = home()?.join(request.id.to_string());
    std::fs::create_dir(&dir).context("could not reserve upload id")?;
    let report = |state: UploadState| -> Result<Value> {
        let mut status = serde_json::to_value(state)?;
        status["project"] = json!(request.project);
        status["id"] = json!(request.id);
        status["submitted"] = json!(false);
        status["retry"] = json!(false);
        Ok(status)
    };
    flow::save(&dir, &report(UploadState::UploadUncertain)?)?;
    let media_id = match image.send(b, &dir, request.project) {
        Ok(id) => id,
        Err(err) => {
            let mut receipt = report(UploadState::UploadUncertain)?;
            receipt["detail"] = json!(format!("{err:#}"));
            receipt["next"] = json!("inspect_project");
            flow::save(&dir, &receipt)?;
            return Err(crate::diagnostics::JobReport(receipt).into());
        }
    };
    let result = report(UploadState::Uploaded { media_id })?;
    flow::save(&dir, &result)?;
    Ok(result)
}

enum Asset<'a> {
    Local(&'a Path),
    Saved(Uuid),
    Character(&'a str),
}

pub fn attach(b: &mut Browser, job: &Job, dir: &Path) -> Result<Value> {
    let frame = !job.frames.is_empty() || !job.frame_ids.is_empty();
    let mut previous = json!([]);
    for asset in job
        .frames
        .iter()
        .chain(&job.refs)
        .map(|path| Asset::Local(path))
        .chain(
            job.frame_ids
                .iter()
                .chain(&job.ref_ids)
                .copied()
                .map(Asset::Saved),
        )
        .chain(job.characters.iter().map(|name| Asset::Character(name)))
    {
        ensure!(b.project == Some(job.project), "wrong project");
        let saved = |id| -> Result<_> {
            Ok(json!({"media":id, "caption":upload::caption(job.project,id)?}))
        };
        let target = match asset {
            Asset::Character(name) => json!({"character":name.trim()}),
            Asset::Local(path) => saved(upload::Image::read(path)?.send(b, dir, job.project)?)?,
            Asset::Saved(id) => saved(id)?,
        };
        let request =
            json!({"project":job.project,"frame":frame,"target":target,"previous":previous});
        let ready = picker(b, "open", &request)?;
        if request["target"]["character"].is_string() {
            type_query(b, "@")?;
        }
        let choice = picker(b, "search", &ready)?;
        if let Some(query) = choice["query"].as_str().filter(|s| !s.is_empty()) {
            if frame {
                b.call("Input.insertText", json!({"text":query}))?;
            } else {
                type_query(b, query)?;
            }
        }
        previous = picker(b, "commit", &choice)?;
        ensure!(previous.is_array(), "attachment readback unavailable");
    }
    Ok(json!({"frame":frame,"project":job.project,"previous":previous}))
}

// Flow's mention search listens for keystrokes as well as input events.
fn type_query(b: &mut Browser, query: &str) -> Result<()> {
    ensure!(
        !query.contains(char::is_control) && query.len() <= 1024,
        "unsupported asset query"
    );
    for key in query.chars() {
        b.call(
            "Input.dispatchKeyEvent",
            json!({"type":"keyDown","key":key,"text":key}),
        )?;
        b.call("Input.dispatchKeyEvent", json!({"type":"keyUp","key":key}))?;
    }
    Ok(())
}

pub fn verify(b: &mut Browser, bound: &Value) -> Result<()> {
    if bound["previous"] != json!([]) {
        picker(b, "verify", bound)?;
    }
    Ok(())
}

fn picker(browser: &mut Browser, op: &str, data: &Value) -> Result<Value> {
    let value = browser.eval(&format!(
        "({})({}, {})",
        include_str!("assets/picker.js"),
        json!(op),
        data
    ))?;
    if let Some(error) = value["error"].as_str() {
        bail!("Flow attachment stopped: {error}")
    }
    Ok(value)
}

#[cfg(test)]
mod tests;
