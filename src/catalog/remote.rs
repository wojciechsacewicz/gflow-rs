use super::*;
use std::time::{Duration, Instant};

pub(super) struct Source {
    pub url: String,
    pub bytes: Option<u64>,
}

pub(super) fn locate(b: &mut Browser, row: &Record, asset: Asset) -> Result<Source> {
    match row.mode {
        Kind::Image => image(b, row.project, asset.media_id),
        Kind::Video => video(b, row.project, asset),
    }
}

fn image(b: &mut Browser, project: Uuid, media_id: Uuid) -> Result<Source> {
    let id = media_id.to_string();
    let start = Instant::now();
    let mut visible = false;
    while start.elapsed() < Duration::from_secs(15) {
        let grid = b.action("grid", &json!({"project":project}))?;
        let mut matches = grid["tiles"]
            .as_array()
            .context("missing grid")?
            .iter()
            .filter(|tile| tile[0] == id);
        if let Some(tile) = matches.next() {
            visible = true;
            ensure!(matches.next().is_none(), "ambiguous Flow media");
            if let Some(url) = tile[1].as_str().and_then(media::original_image) {
                return Ok(Source { url, bytes: None });
            }
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    ensure!(
        !visible,
        "original image source unavailable for selected tile"
    );
    bail!("image ID not visible on the project grid")
}

fn current_workflow(text: &str, media_id: Uuid) -> Option<Uuid> {
    for line in text.lines().map(str::trim).filter(|s| s.starts_with('[')) {
        let Ok(rows) = serde_json::from_str::<Vec<Value>>(line) else {
            continue;
        };
        for frame in rows.iter().filter(|f| f[0] == "wrb.fr" && f[1] == "Zzl0ze") {
            let payload: Value = serde_json::from_str(frame[2].as_str()?).ok()?;
            for item in payload[1].as_array()? {
                if item[0].as_str().and_then(|s| s.parse::<Uuid>().ok()) == Some(media_id) {
                    return item[3][4].as_str()?.parse().ok();
                }
            }
        }
    }
    None
}

pub(super) fn video(b: &mut Browser, project: Uuid, asset: Asset) -> Result<Source> {
    b.call("Network.enable", json!({}))?;
    let url = format!(
        "https://flow.google.com/project/{project}/edit/{}",
        asset.media_id
    );
    let nav = b.call("Page.navigate", json!({"url":url}))?;
    ensure!(nav["errorText"].is_null(), "cannot open clip");
    let start = Instant::now();
    let project_id = project.to_string();
    let media_id = asset.media_id.to_string();
    let mut wanted = asset.workflow_id;
    let mut versions = std::collections::BTreeMap::new();
    while start.elapsed() < Duration::from_secs(45) {
        b.await_reply(Duration::from_millis(500))?;
        for reply in std::mem::take(&mut b.responses) {
            let response = if matches!(reply.status, 0 | 403) {
                Value::Null
            } else {
                b.call("Network.getResponseBody", json!({"requestId":reply.id}))?
            };
            let text = response["body"]
                .as_str()
                .filter(|_| response["base64Encoded"] != true)
                .unwrap_or_default();
            let frames =
                diagnostics::inspect(text, reply.status, None, true, false, &mut Value::Null)?;
            wanted = wanted.or_else(|| current_workflow(text, asset.media_id));
            for frame in frames.iter().filter(|f| f[1] == "as29s") {
                let payload: Value =
                    serde_json::from_str(frame[2].as_str().context("missing clip record")?)?;
                let mut nodes = vec![];
                media::walk(&payload, &mut nodes);
                for node in nodes {
                    if node[1] != project_id || node[2] != media_id || node[5][8][0] != 3 {
                        continue;
                    }
                    let Some(workflow) = node[0].as_str().and_then(|s| s.parse::<Uuid>().ok())
                    else {
                        continue;
                    };
                    let Some(url) = node[7][0][8]
                        .as_str()
                        .filter(|s| s.starts_with("https://flow-content.google/video/"))
                    else {
                        continue;
                    };
                    let Some(bytes) = node[5][13].as_u64().filter(|&n| n > 0) else {
                        continue;
                    };
                    versions.insert(
                        workflow,
                        Source {
                            url: url.to_owned(),
                            bytes: Some(bytes),
                        },
                    );
                }
            }
        }
        let source = wanted.and_then(|id| versions.remove(&id));
        if source.is_some() || start.elapsed() >= Duration::from_secs(2) {
            let state = b.eval(&format!(
                r#"({{origin:location.origin,path:location.pathname,challenge:({})}})"#,
                crate::browser::VISIBLE_CHALLENGE_JS
            ))?;
            ensure!(state["challenge"] != true, "security challenge");
            ensure!(
                state["origin"] != "https://accounts.google.com" && state["path"] != "/about",
                "owner login required"
            );
            ensure!(
                state["origin"] == "https://flow.google.com"
                    && state["path"] == format!("/project/{project}/edit/{media_id}"),
                "project or clip changed"
            );
        }
        if let Some(source) = source {
            ensure!(
                asset.bytes.is_none() || source.bytes == asset.bytes,
                "clip size changed"
            );
            b.call("Network.disable", json!({}))?;
            return Ok(source);
        }
    }
    bail!("no verified clip version and size in project")
}
