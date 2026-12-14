use super::*;
use browser::{Browser, Mode};

fn state() -> Result<PathBuf> {
    let dir = home()?.join("last-project");
    platform::directory().recursive(true).create(&dir)?;
    Ok(dir)
}

pub fn previous() -> Result<Option<Uuid>> {
    let saved = home()?.join("last-project/status.json");
    if saved.try_exists()? {
        let v: Value = serde_json::from_slice(&fs::read(saved)?)?;
        if let Some(value) = v.get("project") {
            return Ok(Some(serde_json::from_value(value.clone())?));
        }
        let id: Uuid = serde_json::from_value(v["creating"].clone())?;
        let report = crate::run(&["status", &id.to_string()], Value::Null).ok();
        let project = report
            .and_then(|v| serde_json::from_value(v["project"].clone()).ok())
            .with_context(|| {
                format!(
                    "project creation uncertain, inspect projects and specify project (job {id})"
                )
            })?;
        return Ok(Some(project));
    }
    let mut latest = None;
    for entry in fs::read_dir(home()?)? {
        let entry = entry?;
        if Uuid::parse_str(&entry.file_name().to_string_lossy()).is_err()
            || !entry.file_type()?.is_dir()
        {
            continue;
        }
        let path = entry.path().join("status.json");
        if !path.try_exists()? {
            continue;
        }
        let meta = path.symlink_metadata()?;
        if !meta.is_file() || meta.len() > 1 << 20 {
            continue;
        }
        let time = meta.modified()?;
        if latest.is_some_and(|(t, _)| time <= t) {
            continue;
        }
        let Ok(report) = serde_json::from_slice::<Value>(&fs::read(path)?) else {
            continue;
        };
        if matches!(
            report["state"].as_str(),
            Some("complete" | "project_created" | "project_named")
        ) && let Ok(id) = serde_json::from_value::<Uuid>(report["project"].clone())
            && !id.is_nil()
        {
            latest = Some((time, id));
        }
    }
    Ok(latest.map(|(_, id)| id))
}

pub fn remember(id: Uuid) -> Result<()> {
    ensure!(!id.is_nil(), "invalid project");
    flow::save(&state()?, &json!({"project":id}))
}

pub fn open(mode: Mode, submit: bool, bound: bool, batch_id: Option<Uuid>) -> Result<Browser> {
    if let Some(batch_id) = batch_id {
        if let Some(id) = batch::default_project(batch_id)? {
            match Browser::open(Some(id), mode) {
                Ok(browser) => return Ok(browser),
                Err(error)
                    if submit
                        && !bound
                        && error.is::<Missing>()
                        && batch::is_automatic_single(batch_id)? =>
                {
                    batch::bind_project(batch_id, id, Uuid::nil())?;
                }
                Err(error) => return Err(error),
            }
        } else if submit
            && !bound
            && batch::is_automatic_single(batch_id)?
            && let Some(id) = previous()?
        {
            ensure!(!id.is_nil(), "invalid saved project");
            match Browser::open(Some(id), mode) {
                Ok(browser) => {
                    batch::bind_project(batch_id, Uuid::nil(), id)?;
                    return Ok(browser);
                }
                Err(error) if error.is::<Missing>() => {}
                Err(error) => return Err(error),
            }
        }
    } else if let Some(id) = previous()? {
        ensure!(!id.is_nil(), "invalid saved project");
        match Browser::open(Some(id), mode) {
            Ok(b) => return Ok(b),
            Err(e) if e.is::<Missing>() => {}
            Err(e) => return Err(e),
        }
    }
    ensure!(
        submit && !bound,
        "no previous project, specify an existing project"
    );
    let mut b = Browser::open(None, mode)?;
    let id = Uuid::new_v4();
    let project = discovery::create_default(&mut b, id, &state()?)?;
    if let Some(batch_id) = batch_id {
        batch::bind_project(batch_id, Uuid::nil(), project)?;
    }
    remember(project)?;
    let url = format!("https://flow.google.com/project/{project}");
    if b.eval("location.href")? != url {
        let reply = b.call("Page.navigate", json!({"url":url}))?;
        ensure!(
            reply["errorText"].is_null(),
            "could not open created project"
        );
    }
    b.project = Some(project);
    b.ready("https://flow.google.com")?;
    Ok(b)
}

#[derive(Debug)]
pub struct Missing;
impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Flow project not found")
    }
}
impl std::error::Error for Missing {}
