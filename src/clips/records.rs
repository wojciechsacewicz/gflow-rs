use super::*;
use catalog::Asset;

fn uuid(value: &Value) -> Option<Uuid> {
    value
        .as_str()?
        .parse::<Uuid>()
        .ok()
        .filter(|id| !id.is_nil())
}

fn selected(payload: &Value, req: &Request) -> Result<Option<Uuid>> {
    let mut nodes = vec![];
    media::walk(payload, &mut nodes);
    let mut versions = nodes.into_iter().filter(|row| {
        uuid(&row[1]) == Some(req.project)
            && uuid(&row[2]) == Some(req.media_id)
            && uuid(&row[0]).is_some()
            && row[5].is_array()
    });
    let mut heads = payload[1]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| uuid(&item[0]) == Some(req.media_id));
    let current = heads
        .next()
        .map(|item| uuid(&item[3][4]).context("invalid current workflow"))
        .transpose()?;
    ensure!(heads.next().is_none(), "ambiguous current clip");
    let Some(row) = versions.find(|row| current.is_none() || uuid(&row[0]) == current) else {
        return Ok(None);
    };
    ensure!(
        current.is_some() || versions.next().is_none(),
        "multiple versions without a current clip"
    );
    ensure!(
        row[7][0].is_array()
            && (row[5][8].is_null() || row[5][8][0] == 3)
            && !row[7][1][6]
                .as_str()
                .is_some_and(|s| s.starts_with("image/")),
        "source must be a completed generated video"
    );
    Ok(uuid(&row[0]))
}

fn inspect(
    browser: &mut Browser,
    prior: bool,
    diag: &mut Value,
    mut visit: impl FnMut(&str, Vec<Value>) -> Result<()>,
) -> Result<()> {
    for reply in std::mem::take(&mut browser.responses) {
        let response = if matches!(reply.status, 0 | 403) {
            Value::Null
        } else {
            browser.call("Network.getResponseBody", json!({"requestId":reply.id}))?
        };
        let text = response["body"]
            .as_str()
            .filter(|_| response["base64Encoded"] != true)
            .unwrap_or_default();
        let mut issue = Value::Null;
        let parsed = diagnostics::inspect(
            text,
            reply.status,
            reply
                .rpc
                .as_deref()
                .filter(|_| reply.matched && browser.submit_requests == 1),
            true,
            prior,
            &mut issue,
        );
        if !issue.is_null() {
            diag["response"] = issue;
        }
        visit(text, parsed?)?;
    }
    Ok(())
}

pub(super) fn source(browser: &mut Browser, req: &Request) -> Result<Uuid> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) {
        browser.await_reply(Duration::from_millis(500))?;
        let mut workflow = None;
        inspect(browser, false, &mut Value::Null, |text, _| {
            for line in text.lines().map(str::trim).filter(|s| s.starts_with('[')) {
                let Ok(rows) = serde_json::from_str::<Vec<Value>>(line) else {
                    continue;
                };
                for frame in rows.iter().filter(|f| f[0] == "wrb.fr" && f[1] == "Zzl0ze") {
                    let payload: Value =
                        serde_json::from_str(frame[2].as_str().context("missing clip listing")?)?;
                    if let Some(id) = selected(&payload, req)? {
                        ensure!(
                            workflow.is_none_or(|old| old == id),
                            "clip changed during lookup"
                        );
                        workflow = Some(id);
                    }
                }
            }
            Ok(())
        })?;
        if let Some(id) = workflow {
            return Ok(id);
        }
    }
    ensure!(
        browser.eval("!!document.querySelector('iframe[src*=\"recaptcha/api2/bframe\"]')")? != true,
        "security challenge"
    );
    bail!("clip not confirmed in project")
}

pub(super) fn prior_warnings(browser: &mut Browser) -> Result<()> {
    inspect(browser, false, &mut Value::Null, |_, frames| {
        ensure!(
            !frames.iter().any(diagnostics::is_submit),
            "unexpected early submission"
        );
        Ok(())
    })
}

pub(super) fn replies(browser: &mut Browser, diag: &mut Value, prior: bool) -> Result<Vec<Value>> {
    let mut output = vec![];
    inspect(browser, prior, diag, |_, frames| {
        output.extend(frames);
        Ok(())
    })?;
    Ok(output)
}

pub(super) enum Progress {
    AwaitingAcceptance,
    Accepted(Asset),
    Finished { asset: Asset, url: Option<String> },
}

impl Progress {
    pub fn record(&self) -> Option<Asset> {
        match self {
            Self::AwaitingAcceptance => None,
            Self::Accepted(asset) | Self::Finished { asset, .. } => Some(*asset),
        }
    }

    pub fn accepted(&self) -> bool {
        self.record().is_some()
    }

    pub fn done(&self) -> bool {
        matches!(self, Self::Finished { .. })
    }

    pub fn advance(self, frame: &Value, pending: &Pending<'_>) -> Result<Self> {
        let submit = diagnostics::is_submit(frame);
        if submit {
            ensure!(
                !self.accepted() && frame[1] == pending.operation.rpc(),
                "unexpected clip submission"
            );
        } else if !self.accepted() || self.done() {
            return Ok(self);
        }
        let payload: Value =
            serde_json::from_str(frame[2].as_str().context("missing clip response")?)?;
        let mut nodes = vec![];
        media::walk(&payload, &mut nodes);
        let mut matches = nodes.into_iter().filter(|row| {
            uuid(&row[1]) == Some(pending.request.project)
                && row[5].is_array()
                && uuid(&row[0]).is_some()
                && uuid(&row[2]).is_some()
                && self.record().is_none_or(|asset| {
                    uuid(&row[0]) == asset.workflow_id && uuid(&row[2]) == Some(asset.media_id)
                })
        });
        let Some(row) = matches.next() else {
            ensure!(!submit, "missing submitted clip record");
            return Ok(self);
        };
        ensure!(
            matches.next().is_none() && uuid(&row[0]) != Some(pending.source_workflow),
            "ambiguous clip result"
        );
        let asset = Asset {
            media_id: uuid(&row[2]).context("missing media ID")?,
            workflow_id: uuid(&row[0]),
            bytes: row[5][13].as_u64().filter(|size| *size > 0),
        };
        Ok(match row[5][8][0].as_u64() {
            Some(3) => Self::Finished {
                asset,
                url: row[7][0][8]
                    .as_str()
                    .filter(|v| v.starts_with("https://flow-content.google/video/"))
                    .map(str::to_owned),
            },
            Some(2 | 6) => Self::Accepted(asset),
            _ => bail!("Flow did not confirm clip generation"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_preserves_media_id_but_must_advance_workflow() {
        let project = Uuid::new_v4();
        let media = Uuid::new_v4();
        let current = Uuid::new_v4();
        let older = Uuid::new_v4();
        let next = Uuid::new_v4();
        let request = Request {
            project,
            media_id: media,
            prompt: "subject".into(),
            duration: Some(4),
            id: Some(Uuid::new_v4()),
            max_credits: 4,
        };
        let record = |workflow, status| {
            json!([
                workflow,
                project,
                media,
                null,
                null,
                [null, null, null, null, null, null, null, null, [status]],
                null,
                [[]]
            ])
        };
        let mut listing = json!([[record(older, 3), record(current, 3)], null]);
        assert!(selected(&listing, &request).is_err());
        listing[1] = json!([[media, null, null, [null, null, null, null, current]]]);
        assert_eq!(selected(&listing, &request).unwrap(), Some(current));
        let pending = Pending {
            operation: Operation::Extend(4),
            id: request.id.unwrap(),
            source_workflow: current,
            dir: Path::new("."),
            released: guard::Release::default(),
            request: &request,
        };
        let submit = |workflow| {
            json!([
                "wrb.fr",
                pending.operation.rpc(),
                record(workflow, 6).to_string()
            ])
        };
        let status = |workflow| json!(["wrb.fr", "jwpduf", record(workflow, 3).to_string()]);
        assert!(
            Progress::AwaitingAcceptance
                .advance(&submit(current), &pending)
                .is_err()
        );
        let accepted = Progress::AwaitingAcceptance
            .advance(&submit(next), &pending)
            .unwrap();
        let still_pending = accepted.advance(&status(current), &pending).unwrap();
        assert!(!still_pending.done());
        let done = still_pending.advance(&status(next), &pending).unwrap();
        assert!(done.done());
        assert_eq!(done.record().unwrap().workflow_id, Some(next));
    }
}
