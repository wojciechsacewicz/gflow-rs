use super::*;
use std::collections::{BTreeMap, HashSet};

fn uuid(value: &Value) -> Option<Uuid> {
    value.as_str()?.parse::<Uuid>().ok().filter(|v| !v.is_nil())
}

fn image_link(node: &Value, media_id: Uuid) -> Option<String> {
    let mut rows = Vec::new();
    media::walk(node, &mut rows);
    let mut source = None;
    for row in rows {
        if uuid(&row[0]).is_some_and(|id| id != media_id)
            && uuid(&row[1]).is_some()
            && uuid(&row[2]).is_some()
        {
            return None;
        }
        for link in row
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .filter_map(media::original_image)
        {
            if source.as_ref().is_some_and(|v| v != &link) {
                return None;
            }
            source = Some(link);
        }
    }
    source
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Debug)]
#[serde(rename_all = "snake_case")]
enum Evidence {
    AwaitingSubmit,
    MatchedReply,
    Identified,
}

pub(crate) struct Capture<'a> {
    job: &'a Job,
    evidence: Evidence,
    excluded: HashSet<Uuid>,
    named: HashSet<Uuid>,
    submitted_media: HashSet<Uuid>,
    known: BTreeMap<Uuid, Asset>,
    ready: HashSet<Uuid>,
    results: BTreeMap<Uuid, String>,
}

impl<'a> Capture<'a> {
    pub fn new(job: &'a Job, before: &Value) -> Result<Self> {
        let mut excluded = before["tiles"]
            .as_array()
            .context("missing grid baseline")?
            .iter()
            .filter_map(|t| uuid(&t[0]))
            .collect::<HashSet<_>>();
        excluded.extend(job.ref_ids.iter().chain(&job.frame_ids));
        excluded.insert(job.project);
        Ok(Self {
            job,
            excluded,
            evidence: Evidence::AwaitingSubmit,
            named: HashSet::new(),
            submitted_media: HashSet::new(),
            known: BTreeMap::new(),
            ready: HashSet::new(),
            results: BTreeMap::new(),
        })
    }

    pub fn matched(&self) -> bool {
        self.evidence != Evidence::AwaitingSubmit
    }

    pub fn metadata(&self) -> Vec<Asset> {
        self.known.values().copied().collect()
    }

    pub fn report(&self, diag: &mut Value) {
        diag["submit_seen"] = json!(self.matched());
        diag["evidence"] = json!(self.evidence);
        diag["media_ids"] = json!(self.known.keys().collect::<Vec<_>>());
    }

    fn identify(&mut self, media_id: Uuid, workflow: Uuid) -> Result<bool> {
        if self.excluded.contains(&media_id) || self.excluded.contains(&workflow) {
            return Ok(false);
        }
        let entry = self.known.entry(media_id).or_insert(Asset {
            media_id,
            workflow_id: Some(workflow),
            bytes: None,
        });
        ensure!(
            entry.workflow_id == Some(workflow)
                && self.known.len() <= usize::from(self.job.count.context("missing count")?),
            "ambiguous Flow results"
        );
        self.evidence = Evidence::Identified;
        Ok(true)
    }

    pub fn observe(&mut self, frames: &[Value], matched_rpc: Option<&str>) -> Result<()> {
        for frame in frames {
            let Some(rpc) = frame[1].as_str() else {
                continue;
            };
            let submit = diagnostics::is_submit(frame);
            if submit {
                ensure!(
                    matched_rpc == Some(rpc) && !self.matched(),
                    "ambiguous submit response"
                );
                self.evidence = Evidence::MatchedReply;
            }
            if !self.matched() {
                continue;
            }
            let Some(text) = frame[2].as_str() else {
                continue;
            };
            let payload: Value = serde_json::from_str(text)?;
            let mut nodes = vec![];
            media::walk(&payload, &mut nodes);
            if rpc == "Z9cAtf" {
                for entry in payload.as_array().into_iter().flatten() {
                    if entry[0].as_array().is_some_and(|pair| pair.len() == 2)
                        && uuid(&entry[0][1]) == Some(self.job.project)
                        && let Some(id) = uuid(&entry[0][0])
                        && !self.excluded.contains(&id)
                    {
                        self.submitted_media.insert(id);
                    }
                    if entry.as_array().is_some_and(|a| a.len() == 1)
                        && let Some(id) = uuid(&entry[0])
                        && !self.excluded.contains(&id)
                    {
                        self.named.insert(id);
                    }
                }
            }
            for &node in &nodes {
                if self.job.duration.is_some() {
                    if uuid(&node[1]) != Some(self.job.project) || !node[5].is_array() {
                        continue;
                    }
                    let (Some(media_id), Some(workflow)) = (uuid(&node[2]), uuid(&node[0])) else {
                        continue;
                    };
                    if submit {
                        self.identify(media_id, workflow)?;
                    }
                    if let Some(asset) = self.known.get_mut(&media_id)
                        && asset.workflow_id == Some(workflow)
                        && node[5][8][0] == 3
                    {
                        self.ready.insert(media_id);
                        if let Some(size) = node[5][13].as_u64().filter(|v| *v > 0) {
                            ensure!(
                                asset.bytes.is_none_or(|old| old == size),
                                "clip size changed"
                            );
                            asset.bytes = Some(size);
                        }
                        if let Some(url) = node[7][0][8]
                            .as_str()
                            .filter(|s| s.starts_with("https://flow-content.google/video/"))
                        {
                            self.results.insert(media_id, url.to_owned());
                        }
                    }
                } else if rpc == "ogiZ0b" {
                    if let (Some(media), Some(workflow)) = (uuid(&node[0]), uuid(&node[2]))
                        && node[6][0][7] == self.job.prompt
                        && nodes.iter().any(|w| {
                            uuid(&w[0]) == Some(workflow) && uuid(&w[4]) == Some(self.job.project)
                        })
                        && self.identify(media, workflow)?
                        && let Some(url) = node[6][0][13].as_str().and_then(media::original_image)
                    {
                        self.results.insert(media, url);
                    }
                } else if matches!(rpc, "Z9cAtf" | "iFxMud") {
                    let ids = if node[0].as_array().is_some_and(|head| head.len() == 3) {
                        &node[0]
                    } else {
                        node
                    };
                    if uuid(&ids[1]) != Some(self.job.project) {
                        continue;
                    }
                    let (Some(media), Some(workflow)) = (uuid(&ids[0]), uuid(&ids[2])) else {
                        continue;
                    };
                    if rpc == "Z9cAtf" {
                        self.named.insert(workflow);
                    } else if !self.submitted_media.contains(&media)
                        && !self.named.contains(&media)
                        && !self.named.contains(&workflow)
                    {
                        continue;
                    }
                    let link = image_link(node, media);
                    if rpc == "Z9cAtf" && link.is_none() {
                        continue;
                    }
                    if self.identify(media, workflow)?
                        && let Some(url) = link
                    {
                        self.results.insert(media, url);
                    }
                }
            }
        }
        Ok(())
    }

    pub fn needs_editor(&self, idle: bool) -> bool {
        self.job.duration.is_some()
            && !self.complete()
            && self.job.count.map(usize::from) == Some(self.known.len())
            && (idle || self.ready.len() == self.known.len())
    }

    pub fn recover_video(&mut self, b: &mut Browser) -> Result<()> {
        ensure!(
            self.needs_editor(true) && b.submit_requests == 1,
            "unconfirmed video submission"
        );
        for asset in self.metadata() {
            if self.results.contains_key(&asset.media_id) {
                continue;
            }
            let source = remote::video(b, self.job.project, asset)?;
            ensure!(
                b.submit_requests == 1,
                "ambiguous submit count, inspect Flow"
            );
            self.known.insert(
                asset.media_id,
                Asset {
                    bytes: source.bytes,
                    ..asset
                },
            );
            self.results.insert(asset.media_id, source.url);
        }
        Ok(())
    }

    pub fn complete(&self) -> bool {
        self.job.count.map(usize::from) == Some(self.results.len())
    }

    pub fn grid(&mut self, ui: &Value) -> Result<bool> {
        if self.job.duration.is_some()
            || self.evidence != Evidence::Identified
            || ui["pending"] != 0
            || self.complete()
        {
            return Ok(false);
        }
        let mut added = false;
        for tile in ui["tiles"].as_array().context("grid unavailable")? {
            if let Some(id) = uuid(&tile[0])
                && self.known.contains_key(&id)
                && !self.results.contains_key(&id)
                && let Some(url) = tile[1].as_str().and_then(media::original_image)
            {
                self.results.insert(id, url);
                added = true;
            }
        }
        Ok(added)
    }

    pub fn finish(self) -> Result<Vec<(Asset, String)>> {
        ensure!(
            !self.results.is_empty(),
            "no attributable result, inspect Flow"
        );
        self.results
            .into_iter()
            .map(|(id, url)| {
                let asset = *self.known.get(&id).context("missing media identity")?;
                Ok((asset, url))
            })
            .collect()
    }
}

#[test]
fn grid_never_attributes_unrelated_media() -> Result<()> {
    let (project, workflow, media, other) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    );
    let job: Job = serde_json::from_value(
        json!({"project":project,"prompt":"PRIVATE","aspect":"16:9","count":1}),
    )?;
    let tile = |id: Uuid| json!({"pending":0,"tiles":[[id,"https://lh3.googleusercontent.com/asb/example"]]});
    let frame = json!([
        "wrb.fr",
        "Z9cAtf",
        json!([[workflow], ["metadata", [other]]]).to_string()
    ]);
    let mut capture = Capture::new(&job, &json!({"tiles":[]}))?;
    assert!(!capture.grid(&tile(other))?);
    assert!(capture.observe(std::slice::from_ref(&frame), None).is_err());
    capture.observe(&[frame], Some("Z9cAtf"))?;
    capture.observe(
        &[json!([
            "wrb.fr",
            "iFxMud",
            json!([
                [media, project, workflow],
                [
                    Uuid::new_v4(),
                    project,
                    other,
                    "https://lh3.googleusercontent.com/asb/other"
                ]
            ])
            .to_string()
        ])],
        None,
    )?;
    assert_eq!(capture.metadata()[0].workflow_id, Some(workflow));
    assert!(!capture.grid(&tile(other))?);
    assert!(!capture.complete());
    assert!(capture.grid(&tile(media))?);
    assert_eq!(capture.finish()?[0].0.media_id, media);
    let mut capture = Capture::new(&job, &json!({"tiles":[]}))?;
    let reply = |rpc: &str, data: Value| json!(["wrb.fr", rpc, data.to_string()]);
    capture.observe(
        &[reply(
            "Z9cAtf",
            json!([[[media, project], 1], [[other, Uuid::new_v4()], 1]]),
        )],
        Some("Z9cAtf"),
    )?;
    capture.observe(
        &[reply(
            "iFxMud",
            json!([[[[media, project, workflow], 2, null]]]),
        )],
        None,
    )?;
    assert!(!capture.complete());
    let done = |id: Uuid, w: Uuid| {
        json!([
            [id, project, w],
            3,
            [["https://lh3.googleusercontent.com/asb/example", [768, 1376]]]
        ])
    };
    capture.observe(
        &[reply(
            "iFxMud",
            json!([[done(other, media), done(media, workflow)]]),
        )],
        None,
    )?;
    let result = capture.finish()?;
    assert_eq!(result[0].0.media_id, media);
    assert_eq!(result[0].0.workflow_id, Some(workflow));
    Ok(())
}

#[test]
fn editor_recovery_requires_confirmed_video_identity() -> Result<()> {
    let (project, workflow, id) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let job: Job = serde_json::from_value(
        json!({"project":project,"prompt":"turn","aspect":"16:9","duration":5,"count":1}),
    )?;
    let mut capture = Capture::new(&job, &json!({"tiles":[]}))?;
    let record = |rpc: &str, w: Uuid, status: u8| {
        json!([
            "wrb.fr",
            rpc,
            json!([[
                w,
                project,
                id,
                null,
                null,
                [null, null, null, null, null, null, null, null, [status]]
            ]])
            .to_string()
        ])
    };
    let done = record("jwpduf", workflow, 3);
    capture.observe(std::slice::from_ref(&done), None)?;
    assert!(!capture.needs_editor(true));
    capture.observe(&[record("YhhmEf", workflow, 6)], Some("YhhmEf"))?;
    capture.observe(&[record("jwpduf", Uuid::new_v4(), 3)], None)?;
    assert!(!capture.needs_editor(false));
    assert!(capture.needs_editor(true));
    capture.observe(&[done], None)?;
    assert!(capture.needs_editor(false));
    let mut payload: Value =
        serde_json::from_str(record("as29s", workflow, 3)[2].as_str().unwrap())?;
    payload[0].as_array_mut().unwrap().extend([
        Value::Null,
        json!([[
            null,
            null,
            null,
            null,
            null,
            null,
            null,
            null,
            "https://flow-content.google/video/sample"
        ]]),
    ]);
    capture.observe(&[json!(["wrb.fr", "as29s", payload.to_string()])], None)?;
    assert!(!capture.needs_editor(true));
    assert_eq!(capture.finish()?[0].0.media_id, id);
    Ok(())
}
