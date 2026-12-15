use super::*;
use browser::Browser;
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Options {
    model: Option<String>,
    #[serde(default)]
    references: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    id: Uuid,
    name: String,
}

enum Request<'a> {
    Credits,
    Doctor,
    Controls(Uuid),
    Options {
        project: Uuid,
        mode: &'a str,
        choice: Options,
    },
    Create(Create),
}

fn parse<'a>(args: &[&'a str], input: &Value) -> Result<Request<'a>> {
    let empty = input.is_null() || input.as_object().is_some_and(|o| o.is_empty());
    match args {
        ["credits"] if empty => Ok(Request::Credits),
        ["doctor", "live"] if empty => Ok(Request::Doctor),
        ["doctor", "live", "--deep", id] if empty => {
            let project = Uuid::parse_str(id).context("invalid project")?;
            ensure!(!project.is_nil(), "invalid project");
            Ok(Request::Controls(project))
        }
        ["options", mode, project] if MODES.contains(mode) => {
            let project = Uuid::parse_str(project).context("invalid project")?;
            ensure!(!project.is_nil(), "invalid project");
            let choice: Options = if empty {
                Options::default()
            } else {
                serde_json::from_value(input.clone())
                    .map_err(|_| anyhow::anyhow!("invalid options"))?
            };
            ensure!(
                !choice.references || *mode == "video",
                "references selection is video only"
            );
            if let Some(model) = &choice.model {
                ensure!(
                    !model.trim().is_empty()
                        && model.len() <= 150
                        && !model.contains(char::is_control),
                    "invalid model"
                );
            }
            Ok(Request::Options {
                project,
                mode,
                choice,
            })
        }
        ["project", "create"] => {
            let create: Create = serde_json::from_value(input.clone())
                .map_err(|_| anyhow::anyhow!("expected project name and id UUID"))?;
            ensure!(!create.id.is_nil(), "expected nonzero id");
            ensure!(
                !create.name.trim().is_empty()
                    && create.name.len() <= 150
                    && !create.name.contains(char::is_control),
                "invalid project name"
            );
            ensure!(
                !home()?.join(create.id.to_string()).try_exists()?,
                "duplicate job id, use status"
            );

            Ok(Request::Create(create))
        }
        _ => bail!("invalid discovery request"),
    }
}

pub fn validate(args: &[&str], input: &Value) -> Result<()> {
    parse(args, input).map(drop)
}

pub fn run(b: &mut Browser, args: &[&str], input: &Value) -> Result<Value> {
    match parse(args, input)? {
        Request::Credits => {
            let credits = balance(&reply(b, "nzlxg")?)?;
            Ok(json!({"credits":credits,"source":"flow.google.com","submitted":false}))
        }
        Request::Controls(project) => {
            ensure!(b.project == Some(project), "wrong project");
            b.action("doctor", &json!({"project":project}))
        }
        Request::Doctor => {
            page(b, "home", &Value::Null)?;
            Ok(
                json!({"projects_page_ready":true,"session_checked":true,"signed_in":true,"submitted":false}),
            )
        }
        Request::Options {
            project,
            mode,
            choice,
        } => {
            ensure!(b.project == Some(project), "wrong project");
            let model = choice
                .model
                .map(|s| json!(request::model(&s)))
                .unwrap_or_else(|| caps(b.mode)[mode]["model"].clone());
            let job = json!({"project":project,"mode":mode,"model":model,"refs":u8::from(choice.references)});
            let selected = b.action("inspect", &job)?;
            let settings = page(
                b,
                "options",
                &json!({"project":project,"model":selected["model"],"mode":mode,"references":choice.references}),
            )?;
            if settings["aspect_menu"] == true {
                flow::escape(b)?;
            }
            flow::close_settings(b)?;
            Ok(settings)
        }
        Request::Create(create) => create_project(b, create),
    }
}

fn page(b: &mut Browser, op: &str, data: &Value) -> Result<Value> {
    let state = b.eval(&format!(
        "({})({}, {})",
        include_str!("discovery/page.js"),
        json!(op),
        data
    ))?;
    if let Some(error) = state["error"].as_str() {
        let diag = browser::format_dom_diag(&state["dom"]);
        if diag.is_empty() {
            bail!("Flow stopped: {error}")
        }
        bail!("Flow stopped: {error} ({diag})")
    }
    ensure!(state.is_object(), "missing discovery data");
    Ok(state)
}

fn balance(data: &Value) -> Result<u64> {
    let a = data.as_array().context("missing Flow balance")?;
    if let Some(amount) = a.first().and_then(Value::as_u64) {
        return Ok(amount);
    }
    ensure!(
        a.len() >= 7
            && a[0].is_null()
            && (a[1].is_null() || a[1].is_i64())
            && a[2].is_i64()
            && a[3].is_i64()
            && a[5].is_null()
            && a[6].is_array(),
        "unrecognized Flow balance"
    );
    Ok(0)
}

fn payload(text: &str, rpc: &str) -> Result<Option<Value>> {
    let mut matched = None;
    for line in text.lines().map(str::trim).filter(|s| s.starts_with('[')) {
        let Ok(rows) = serde_json::from_str::<Vec<Value>>(line) else {
            continue;
        };
        for frame in rows {
            if frame[0] != "wrb.fr" || frame[1] != rpc {
                continue;
            }
            ensure!(matched.is_none(), "ambiguous Flow reply");
            let raw = frame[2].as_str().context("Flow operation rejected")?;
            matched = Some(serde_json::from_str(raw).context("unreadable Flow reply")?);
        }
    }
    Ok(matched)
}

fn reply(b: &mut Browser, rpc: &str) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        b.await_reply(deadline.saturating_duration_since(Instant::now()))?;
        let mut result = None;
        for r in std::mem::take(&mut b.responses) {
            ensure!(r.status != 403, "security challenge");
            if r.status != 200 {
                continue;
            }
            let body = b.call("Network.getResponseBody", json!({"requestId":r.id}))?;
            let Some(text) = body["body"]
                .as_str()
                .filter(|_| body["base64Encoded"] != true)
            else {
                continue;
            };
            ensure!(
                !text.contains("PUBLIC_ERROR_UNUSUAL_ACTIVITY"),
                "security challenge"
            );
            if let Some(found) = payload(text, rpc)? {
                ensure!(result.is_none(), "ambiguous Flow reply");
                result = Some(found);
            }
        }
        if let Some(value) = result {
            return Ok(value);
        }
    }
    bail!("Flow did not confirm the requested operation")
}

#[derive(serde::Serialize)]
#[serde(tag = "state")]
enum Creation {
    #[serde(rename = "project_create_uncertain")]
    Uncertain,
    #[serde(rename = "project_created")]
    Created { project: Uuid },
    #[serde(rename = "project_named")]
    Named { project: Uuid },
}

impl Creation {
    fn record(self, dir: &std::path::Path, id: Uuid) -> Result<Value> {
        let mut report = serde_json::to_value(&self)?;
        report["id"] = json!(id);
        report["retry"] = json!(false);
        if matches!(self, Self::Uncertain) {
            flow::save(dir, &report)?;
        } else {
            flow::save_result(dir, &mut report);
            if report["status_write_failed"] == true {
                report["code"] = json!("status_write_failed");
                report["creation_id"] = json!(id);
                report["detail"] = json!(
                    "project created but receipt could not be saved, use the returned project ID and do not recreate"
                );
                return Err(diagnostics::JobReport(report).into());
            }
        }
        Ok(report)
    }
}

fn create_project(b: &mut Browser, create: Create) -> Result<Value> {
    let Create { id, name } = create;
    let (project, created) = create_once(b, id, None)?;
    project::remember(project)?;
    let dir = home()?.join(id.to_string());
    if created[1][0] != name {
        rename_project(b, project, &name).with_context(|| {
            format!("project {project} was created, rename unconfirmed, use status {id}")
        })?;
    }
    Creation::Named { project }.record(&dir, id)
}

pub fn create_default(b: &mut Browser, id: Uuid, state: &std::path::Path) -> Result<Uuid> {
    create_once(b, id, Some(state)).map(|(project, _)| project)
}

fn create_once(
    b: &mut Browser,
    id: Uuid,
    state: Option<&std::path::Path>,
) -> Result<(Uuid, Value)> {
    page(b, "home", &Value::Null)?;
    b.call("Network.enable", json!({}))?;
    let dir = crate::batch::reserve_dir(id, None)?;
    Creation::Uncertain.record(&dir, id)?;
    if let Some(state) = state {
        flow::save(state, &json!({"creating":id}))?;
    }

    b.begin_capture();
    let created = page(b, "create", &Value::Null)
        .and_then(|_| reply(b, "jHPbke"))
        .context("create outcome uncertain, inspect Flow before another attempt")?;
    let project: Uuid =
        serde_json::from_value(created[0].clone()).context("unconfirmed creation, inspect Flow")?;
    ensure!(!project.is_nil(), "unconfirmed creation, inspect Flow");
    Creation::Created { project }.record(&dir, id)?;
    Ok((project, created))
}

fn rename_project(b: &mut Browser, project: Uuid, name: &str) -> Result<()> {
    let data = json!({"project":project,"name":name});
    page(b, "select_title", &data)?;
    b.begin_capture();
    b.call("Input.insertText", json!({"text":name}))?;
    page(b, "check_title", &data)?;
    for event in ["keyDown", "keyUp"] {
        b.call(
            "Input.dispatchKeyEvent",
            json!({"type":event,"key":"Enter","code":"Enter","windowsVirtualKeyCode":13}),
        )?;
    }
    ensure!(reply(b, "o8DA4")?[0] == name, "unconfirmed title");
    Ok(())
}
