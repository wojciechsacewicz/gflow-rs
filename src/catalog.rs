use super::*;
use browser::Browser;
use serde::Serialize;
use std::{io::Write, path::Path};

pub(crate) mod attribution;
mod output;
mod remote;
pub use output::{
    check_destination, deliver, delivery, directory_target, image_targets, output_parent,
    preflight_output, publish,
};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Image,
    Video,
}

impl Kind {
    fn supports(self, aspect: &str) -> bool {
        ASPECTS[..if self.is_video() { 2 } else { ASPECTS.len() }].contains(&aspect)
    }
    fn is_video(self) -> bool {
        self == Self::Video
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Asset {
    pub media_id: Uuid,
    pub workflow_id: Option<Uuid>,
    pub bytes: Option<u64>,
}

#[derive(Deserialize, Serialize)]
struct Record {
    id: Uuid,
    project: Uuid,
    mode: Kind,
    aspect: String,
    count: u8,
    items: Vec<Asset>,
}

impl Record {
    fn validate(&self) -> Result<()> {
        ensure!(
            !self.id.is_nil()
                && !self.project.is_nil()
                && self.mode.supports(&self.aspect)
                && (1..=4).contains(&self.count)
                && !self.items.is_empty()
                && self.items.len() <= usize::from(self.count)
                && self
                    .items
                    .iter()
                    .enumerate()
                    .all(|(index, asset)| !asset.media_id.is_nil()
                        && asset.media_id != self.project
                        && asset.workflow_id.is_none_or(|id| !id.is_nil())
                        && !self.items[..index]
                            .iter()
                            .any(|a| a.media_id == asset.media_id)),
            "invalid media catalog"
        );
        Ok(())
    }

    fn check_evidence(&self, report: &Value) -> Result<()> {
        for (key, expected) in [
            ("project", json!(self.project)),
            ("mode", json!(self.mode)),
            ("aspect", json!(self.aspect)),
            ("count", json!(self.count)),
            ("requested", json!(self.count)),
        ] {
            ensure!(
                report.get(key).is_none_or(|value| *value == expected),
                "media catalog conflicts with generation {key}"
            );
        }
        let matches = |v: &Value| {
            self.items.iter().any(|a| {
                v["media_id"] == json!(a.media_id)
                    && v.get("workflow_id")
                        .is_none_or(|w| *w == json!(a.workflow_id))
            })
        };
        if report.get("media_id").is_some() || report.get("workflow_id").is_some() {
            ensure!(
                self.items.len() == 1 && matches(report),
                "media catalog conflicts with clip identity"
            );
        }
        for source in [report, &report["diagnostics"]] {
            if let Some(ids) = source.get("media_ids") {
                let mut ids = serde_json::from_value::<Vec<Uuid>>(ids.clone())?;
                ids.sort_unstable();
                let mut expected = self.items.iter().map(|a| a.media_id).collect::<Vec<_>>();
                expected.sort_unstable();
                ensure!(
                    ids == expected,
                    "media catalog conflicts with generation IDs"
                );
            }
        }
        let mut seen = std::collections::HashSet::new();
        if let Some(files) = report.get("files") {
            let files = files.as_array().context("invalid result files")?;
            ensure!(
                files.len() <= self.items.len()
                    && (report["state"] != "complete" || files.len() == usize::from(self.count))
                    && (report["state"] != "partial" || files.len() < usize::from(self.count)),
                "media catalog conflicts with result count"
            );
            for file in files {
                if file.get("media_id").is_some() || file.get("workflow_id").is_some() {
                    ensure!(
                        matches(file)
                            && file["media_id"].as_str().is_some_and(|id| seen.insert(id)),
                        "media catalog conflicts with saved file"
                    );
                }
            }
        }
        if let Some(missing) = report.get("missing_ids") {
            for id in missing.as_array().context("invalid missing IDs")? {
                ensure!(
                    self.items.iter().any(|a| *id == json!(a.media_id))
                        && id.as_str().is_some_and(|id| seen.insert(id)),
                    "media catalog conflicts with missing IDs"
                );
            }
        }
        Ok(())
    }

    fn extends(&self, old: &Self) -> bool {
        self.id == old.id
            && self.project == old.project
            && self.mode == old.mode
            && self.aspect == old.aspect
            && self.count == old.count
            && old.items.iter().all(|prev| {
                self.items.iter().any(|item| {
                    prev.media_id == item.media_id
                        && prev.workflow_id == item.workflow_id
                        && (prev.bytes.is_none() || prev.bytes == item.bytes)
                })
            })
    }
}

fn manifest(dir: &Path, id: Uuid) -> Result<Option<Record>> {
    ensure!(
        dir.ends_with(id.to_string()) && dir.symlink_metadata()?.is_dir(),
        "invalid job directory"
    );
    let path = dir.join("media.json");
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
        Ok(m) => ensure!(m.is_file() && m.len() <= 65536, "invalid media catalog"),
    }
    let file = crate::platform::file().read(true).open(path)?;
    let row: Record = serde_json::from_reader(file)?;
    ensure!(row.id == id, "wrong job catalog");
    row.validate()?;
    Ok(Some(row))
}

fn read_record(id: Uuid) -> Result<Record> {
    manifest(&home()?.join(id.to_string()), id)?
        .context("no recorded IDs for this job, inspect Flow before retrying")
}

pub fn record_clip(dir: &Path, id: Uuid, project: Uuid, aspect: &str, asset: Asset) -> Result<()> {
    save(
        dir,
        &Record {
            id,
            project,
            mode: Kind::Video,
            aspect: aspect.to_owned(),
            count: 1,
            items: vec![asset],
        },
    )
}

pub fn record(job: &Job, dir: &Path, items: Vec<Asset>) -> Result<()> {
    save(
        dir,
        &Record {
            id: job.id.context("missing job id")?,
            project: job.project,
            mode: if job.duration.is_some() {
                Kind::Video
            } else {
                Kind::Image
            },
            aspect: job.aspect.clone().context("missing aspect")?,
            count: job.count.context("missing requested count")?,
            items,
        },
    )
}

fn save(dir: &Path, row: &Record) -> Result<()> {
    row.validate()?;
    let old = manifest(dir, row.id)?;
    ensure!(
        old.as_ref().is_none_or(|prior| row.extends(prior)),
        "conflicting media catalog"
    );
    let temp = dir.join(format!("{}.pending", Uuid::new_v4()));
    let mut file = crate::platform::file()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let commit = (|| -> Result<()> {
        file.write_all(&serde_json::to_vec(row)?)?;
        file.sync_all()?;
        let path = dir.join("media.json");
        if old.is_some() {
            fs::rename(&temp, path)?;
        } else {
            fs::hard_link(&temp, path)?;
        }
        Ok(())
    })();
    let _ = fs::remove_file(temp);
    commit?;
    crate::platform::sync_dir(dir).context("media catalog published but durability uncertain")?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Library {
    project: Option<Uuid>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Download {
    project: Option<Uuid>,
    media_id: Uuid,
    mode: Option<Kind>,
    aspect: Option<String>,
    out: Option<PathBuf>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recover {
    #[serde(default)]
    repair: bool,
    project: Option<Uuid>,
    id: Uuid,
    out: Option<PathBuf>,
}

fn jobs(project: Option<Uuid>, damaged: &mut Vec<Uuid>) -> Result<Vec<Record>> {
    let mut rows = Vec::new();
    for entry in fs::read_dir(home()?)? {
        let entry = entry?;
        let Ok(id) = Uuid::parse_str(&entry.file_name().to_string_lossy()) else {
            continue;
        };
        if !entry.file_type()?.is_dir() || !entry.path().join("media.json").try_exists()? {
            continue;
        }
        let Ok(row) = read_record(id) else {
            damaged.push(id);
            continue;
        };
        if project.is_none_or(|p| p == row.project) {
            rows.push(row)
        }
    }
    rows.sort_by_key(|r| r.id);
    Ok(rows)
}

fn cached(dir: &Path, asset: Asset, mode: Kind) -> Result<Option<PathBuf>> {
    let mut source = None;
    let extensions: &[&str] = if mode.is_video() {
        &["mp4"]
    } else {
        &["jpg", "png", "webp"]
    };
    for ext in extensions {
        let path = dir.join(format!("{}.{ext}", asset.media_id));
        match path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
            Ok(m) => {
                ensure!(
                    m.is_file()
                        && source.is_none()
                        && asset.bytes.is_none_or(|size| m.len() == size),
                    "invalid or ambiguous cached file"
                );
                source = Some(path);
            }
        }
    }
    Ok(source)
}

fn library(input: &Value) -> Result<Value> {
    let query = if input.is_null() {
        Library { project: None }
    } else {
        serde_json::from_value(input.clone())?
    };
    let mut items = vec![];
    let mut damaged = Vec::new();
    for row in jobs(query.project, &mut damaged)? {
        let dir = home()?.join(row.id.to_string());
        for asset in row.items {
            let Ok(path) = cached(&dir, asset, row.mode) else {
                if damaged.last() != Some(&row.id) {
                    damaged.push(row.id);
                }
                continue;
            };
            items.push(json!({"id":row.id,"project":row.project,"mode":row.mode,"aspect":row.aspect,"media_id":asset.media_id,"workflow_id":asset.workflow_id,"path":path}));
        }
    }
    let mut report = json!({"items":items,"paths_verified":false});
    if !damaged.is_empty() {
        report["damaged_jobs"] = json!(damaged);
    }
    Ok(report)
}

struct Fetch {
    dir: PathBuf,
    record: Record,
    repair: bool,
    damaged: Vec<Uuid>,
    out: Option<PathBuf>,
}

fn request(args: &[&str], input: &Value) -> Result<Fetch> {
    match args {
        ["recover"] => {
            let query: Recover = serde_json::from_value(input.clone())?;
            let row = read_record(query.id)?;
            batch::check_media(
                row.id,
                if row.mode.is_video() {
                    "video"
                } else {
                    "image"
                },
                row.project,
                row.count,
            )?;
            ensure!(
                query.project.is_none_or(|p| p == row.project),
                "wrong project for job"
            );

            Ok(Fetch {
                dir: home()?.join(row.id.to_string()),
                record: row,
                repair: query.repair,
                damaged: vec![],
                out: query.out,
            })
        }
        ["download"] => {
            let query: Download = serde_json::from_value(input.clone())?;
            ensure!(
                query.project.is_none_or(|p| !p.is_nil()) && !query.media_id.is_nil(),
                "invalid media request"
            );

            let mut damaged = Vec::new();
            let mut rows = jobs(query.project, &mut damaged)?
                .into_iter()
                .filter_map(|mut row| {
                    row.items.retain(|i| i.media_id == query.media_id);
                    row.count = 1;
                    (!row.items.is_empty()).then_some(row)
                });
            if let Some(row) = rows.next() {
                ensure!(
                    rows.next().is_none(),
                    "multiple versions or projects, specify project or use recover with a job ID"
                );
                ensure!(
                    query.mode.is_none_or(|m| m == row.mode)
                        && query.aspect.is_none_or(|a| a == row.aspect),
                    "media request conflicts with catalog"
                );
                return Ok(Fetch {
                    dir: home()?.join(row.id.to_string()),
                    record: row,
                    repair: false,
                    damaged,
                    out: query.out,
                });
            }
            let project = query
                .project
                .context("uncatalogued media requires project")?;
            let mode = query
                .mode
                .context("uncatalogued media requires mode and aspect")?;
            let aspect = query
                .aspect
                .context("uncatalogued media requires mode and aspect")?;
            ensure!(mode.supports(&aspect), "invalid aspect");
            let mut dir = home()?;
            for component in [
                "downloads".to_owned(),
                project.to_string(),
                query.media_id.to_string(),
            ] {
                dir.push(component);
                match dir.symlink_metadata() {
                    Ok(m) => ensure!(m.is_dir(), "invalid download storage"),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(e) => return Err(e.into()),
                }
            }
            let record = Record {
                id: Uuid::nil(),
                project,
                mode,
                aspect,
                count: 1,
                items: vec![Asset {
                    media_id: query.media_id,
                    workflow_id: None,
                    bytes: None,
                }],
            };
            Ok(Fetch {
                dir,
                record,
                repair: false,
                damaged,
                out: query.out,
            })
        }
        _ => bail!("unknown catalog operation"),
    }
}

fn validated_cache(id: Uuid, file: &Value, export: bool) -> Result<PathBuf> {
    let dir = home()?.join(id.to_string());
    let source = if export {
        let ext = file["ext"].as_str().context("missing export format")?;
        ensure!(
            matches!(ext, "mp4" | "png" | "jpg" | "webp"),
            "invalid format"
        );
        dir.join(format!("export.{ext}"))
    } else {
        let row = read_record(id)?;
        let asset = row
            .items
            .iter()
            .find(|a| {
                file["media_id"] == json!(a.media_id) && file["workflow_id"] == json!(a.workflow_id)
            })
            .context("unknown asset")?;
        cached(&dir, *asset, row.mode)?.context("missing cached result")?
    };
    ensure!(source.symlink_metadata()?.is_file(), "invalid cache");
    if let Some(expected) = file["sha256"].as_str() {
        ensure!(media::digest(&source)? == expected, "cached result changed");
    } else {
        let actual = media::inspect(
            &source,
            "",
            source.extension().is_some_and(|ext| ext == "mp4"),
        )?;
        ensure!(
            actual["width"] == file["width"] && actual["height"] == file["height"],
            "cached dimensions changed"
        );
    }
    Ok(source)
}

pub fn check_paths(id: Uuid, report: &mut Value) {
    let export = report["operation"] == "upscale";
    let mut missing = false;
    if let Some(files) = report["files"].as_array_mut() {
        for file in files.iter_mut().filter(|v| v.is_object()) {
            let dest = file["path"].as_str().map(Path::new);
            if let Some(path) = dest
                && let Some(expected) = file["sha256"].as_str()
                && path.symlink_metadata().is_ok_and(|m| m.is_file())
                && media::digest(path).is_ok_and(|hash| hash == expected)
            {
                continue;
            }
            let external = file["external_path"].as_str().map(Path::new).filter(|p| {
                p.is_absolute()
                    && p.symlink_metadata().is_ok_and(|m| m.is_file())
                    && file["sha256"].as_str().is_some_and(|expected| {
                        media::digest(p).is_ok_and(|actual| actual == expected)
                    })
            });
            let fallback = validated_cache(id, file, export).ok();
            if file["sha256"].is_null()
                && let (Some(path), Some(source)) = (dest, &fallback)
                && output::verify_copy(source, path).is_ok()
            {
                continue;
            }
            missing = true;
            let external = external.map(Path::to_owned);
            file["original_path"] = file["path"].take();
            if let Some(copy) = external {
                file["path"] = json!(copy);
                file["source"] = json!("external");
                continue;
            }
            file["path"] = json!(fallback);
            if fallback.is_some() {
                file["source"] = json!("cache");
            }
        }
    }
    if missing {
        report["delivery_unavailable"] = json!(true);
        report["warning"] =
            json!("saved output missing or changed, check files for verified copies");
        if report["code"] != "flow_security_warning" {
            report["next"] = json!(if export {
                "inspect_local_export"
            } else {
                "recover"
            });
        }
        report["retry"] = json!(false);
    }
}

pub fn check_recovery(id: Uuid, original: &Value, delivery: &Value) -> Result<()> {
    let row = read_record(id)?;
    row.check_evidence(original)?;
    row.check_evidence(delivery)?;
    let files = delivery["files"]
        .as_array()
        .context("missing delivery files")?;
    ensure!(
        delivery["id"] == json!(id)
            && delivery["project"] == json!(row.project)
            && delivery["recovered"] == true
            && files.len() == row.items.len()
            && delivery["state"] == json!(self::delivery(files.len(), row.count))
            && files.iter().all(|f| f["media_id"].is_string()
                && f["path"].is_string()
                && row.items.iter().any(|a| f["media_id"] == json!(a.media_id)
                    && f["workflow_id"] == json!(a.workflow_id))),
        "invalid delivery receipt"
    );
    Ok(())
}

pub fn verify_delivery(
    id: Uuid,
    report: &Value,
    mode: &str,
    project: Option<Uuid>,
    count: Option<u8>,
) -> Result<()> {
    let row = read_record(id)?;
    row.check_evidence(report.get("generation").unwrap_or(report))?;
    let dir = home()?.join(id.to_string());
    let files = report["files"]
        .as_array()
        .context("missing delivery files")?;
    ensure!(
        report["id"] == id.to_string()
            && json!(row.mode) == mode
            && project.is_none_or(|p| row.project == p)
            && count.is_none_or(|n| n == row.count)
            && report["project"] == row.project.to_string()
            && !files.is_empty()
            && ((report["state"] == "partial" && files.len() < usize::from(row.count))
                || (report["state"] == "complete" && files.len() == usize::from(row.count))),
        "delivery does not match batch row"
    );
    let mut seen = std::collections::HashSet::new();
    for file in files {
        let asset = row
            .items
            .iter()
            .find(|asset| {
                file["media_id"] == asset.media_id.to_string()
                    && file["workflow_id"] == json!(asset.workflow_id)
            })
            .context("unrelated delivery result")?;
        ensure!(seen.insert(asset.media_id), "duplicate delivery result");
        let source = cached(&dir, *asset, row.mode)?.context("missing cached delivery result")?;
        if let Some(expected) = file["sha256"].as_str() {
            ensure!(media::digest(&source)? == expected, "cached result changed");
        } else {
            media::inspect(&source, &row.aspect, row.mode.is_video())?;
        }
        let path = Path::new(file["path"].as_str().context("missing file path")?);
        if source != path {
            output::verify_copy(&source, path)?;
        }
    }
    Ok(())
}

fn restore_copy(dir: &Path, row: &Record, asset: Asset, files: &[&Value]) -> Result<Option<Value>> {
    for file in files {
        let (Some(expected), Some(path)) = (
            file["sha256"].as_str(),
            file["external_path"].as_str().or(file["path"].as_str()),
        ) else {
            continue;
        };
        let path = Path::new(path);
        if !path.is_absolute()
            || path.parent() == Some(dir)
            || !path
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && asset.bytes.is_none_or(|n| m.len() == n))
        {
            continue;
        }
        let tmp = dir.join(format!("{}.part", Uuid::new_v4()));
        let result = (|| -> Result<Option<Value>> {
            let mut input = platform::file().read(true).open(path)?;
            let mut output = platform::file().write(true).create_new(true).open(&tmp)?;
            io::copy(&mut input, &mut output)?;
            output.sync_all()?;
            drop(output);
            if media::digest(&tmp)? != expected {
                return Ok(None);
            }
            let mut checked = media::inspect(&tmp, &row.aspect, row.mode.is_video())?;
            ensure!(checked["sha256"] == expected, "restored file changed");
            let dest = dir.join(format!(
                "{}.{}",
                asset.media_id,
                checked["ext"].as_str().context("missing format")?
            ));
            if let Some(old) = cached(
                dir,
                Asset {
                    bytes: None,
                    ..asset
                },
                row.mode,
            )? {
                ensure!(old == dest, "conflicting cached format");
            }
            fs::rename(&tmp, &dest)?;
            platform::sync_dir(dir)?;
            checked["path"] = json!(dest);
            Ok(Some(checked))
        })();
        let _ = fs::remove_file(tmp);
        if let Some(checked) = result? {
            return Ok(Some(checked));
        }
    }
    Ok(None)
}

fn fetch(
    args: &[&str],
    input: &mut Value,
    mut browser: Option<&mut Browser>,
) -> Result<Option<Value>> {
    let recovery = if args == ["recover"] {
        let id: Uuid = serde_json::from_value(input["id"].clone())?;
        let dir = home()?.join(id.to_string());
        ensure!(dir.is_dir(), "job not found, check the recovery ID");
        let file = platform::file()
            .create(true)
            .write(true)
            .truncate(false)
            .open(dir.join("active"))?;
        if let Err(error) = file.try_lock() {
            if matches!(error, fs::TryLockError::WouldBlock) {
                return Err(diagnostics::JobReport(json!({"id":id,"code":"job_active","active":true,"next":"wait","detail":"job still active, wait before recovery"})).into());
            }
            return Err(error.into());
        }
        Some(file)
    } else {
        None
    };
    let Fetch {
        dir,
        record: row,
        repair,
        damaged,
        out,
    } = request(args, input)?;
    let generation = if !row.id.is_nil() {
        let generation = batch::Generation::read(&dir, row.id)?;
        if let Some(report) = &generation.report {
            if args == ["recover"] {
                row.check_evidence(report)?;
            } else {
                read_record(row.id)?.check_evidence(report)?;
            }
        }
        Some(generation)
    } else {
        None
    };
    if input["project"].is_null() {
        input["project"] = json!(row.project);
    }
    if row.count == 1
        && let Some(file) = out.as_deref().filter(|p| p.is_file())
    {
        ensure!(!file.is_symlink(), "invalid output");
        output_parent(file)?;
    } else {
        output::check_copy(out.as_deref(), row.count, row.mode.is_video())?;
    }
    let prior = generation.as_ref().and_then(|g| {
        let bytes = fs::read(dir.join("delivery/status.json")).ok()?;
        let delivery = serde_json::from_slice::<Value>(&bytes).ok()?;
        ((g.warning().is_some() || delivery.get("generation_digest") == Some(&g.digest))
            && check_recovery(row.id, g.report.as_ref().unwrap_or(&Value::Null), &delivery).is_ok())
        .then_some(delivery)
    });
    let security_warning = generation
        .as_ref()
        .and_then(|g| g.report.as_ref())
        .is_some_and(|r| {
            r["code"] == "flow_security_warning" || r["detail"].as_str().is_some_and(security_stop)
        });
    let protect = |mut report: Value| {
        if security_warning {
            report["code"] = json!("flow_security_warning");
            report["next"] = json!("inspect_flow");
        }
        report
    };
    let mut verified = vec![];
    let mut failure = None;
    let mut needs_remote = false;
    for asset in &row.items {
        let result = (|| -> Result<Option<Value>> {
            let records = [
                generation.as_ref().and_then(|g| g.report.as_ref()),
                prior.as_ref(),
            ]
            .into_iter()
            .flatten()
            .filter_map(|r| {
                r["files"]
                    .as_array()?
                    .iter()
                    .find(|f| f["media_id"] == json!(asset.media_id) && f["sha256"].is_string())
            })
            .collect::<Vec<_>>();
            let expected = records.first().map(|f| &f["sha256"]);
            ensure!(
                records.iter().all(|f| Some(&f["sha256"]) == expected),
                "conflicting recorded hashes"
            );
            let local = cached(&dir, *asset, row.mode).and_then(|path| {
                path.map(|source| -> Result<Value> {
                    let mut checked = match records.first().map(|r| (r["ext"].as_str(),r["width"].as_u64(),r["height"].as_u64())) {
                        Some((Some(ext),Some(width),Some(height))) => {
                            media::validate_dimensions(width,height,&row.aspect)?;
                            json!({"width":width,"height":height,"ext":ext,"sha256":media::digest(&source)?})
                        }
                        _ => media::inspect(&source, &row.aspect, row.mode.is_video())?,
                    };
                    ensure!(
                        source.extension().and_then(|v| v.to_str()) == checked["ext"].as_str(),
                        "cached format mismatch"
                    );
                    ensure!(
                        expected.is_none_or(|hash| checked["sha256"] == *hash),
                        "media bytes differ from recorded result"
                    );
                    checked["path"] = json!(source);
                    Ok(checked)
                })
                .transpose()
            });
            if let Ok(Some(file)) = local {
                return Ok(Some(file));
            }
            if recovery.is_some()
                && let Some(file) = restore_copy(&dir, &row, *asset, &records)?
            {
                return Ok(Some(file));
            }
            let repair = local.is_err() && recovery.is_some() && repair && expected.is_some();
            if !repair && let Err(error) = local {
                return Err(diagnostics::JobReport(json!({"code":"cache_damaged","id":row.id,"detail":format!("{error:#}"),"next":if expected.is_some(){"recover_with_repair"}else{"inspect_flow"},"retry":false})).into());
            }
            let mut file = {
                if security_warning || failure.is_some() {
                    return Ok(None);
                }
                let Some(b) = browser.as_deref_mut() else {
                    return Ok(None);
                };
                ensure!(b.project == Some(row.project), "project mismatch");
                let source = remote::locate(b, &row, *asset)?;
                fs::create_dir_all(&dir)?;
                media::save_result(
                    b,
                    &source.url,
                    &dir.join(format!(
                        "{}.part",
                        if repair {
                            Uuid::new_v4()
                        } else {
                            asset.media_id
                        }
                    )),
                    &row.aspect,
                    row.mode.is_video(),
                    source.bytes,
                )?
            };
            let temp = PathBuf::from(file["path"].as_str().context("missing downloaded path")?);
            let accepted = (|| -> Result<()> {
                ensure!(
                    expected.is_none_or(|hash| file["sha256"] == *hash),
                    "media bytes differ from recorded result"
                );
                if repair {
                    let old = cached(
                        &dir,
                        Asset {
                            bytes: None,
                            ..*asset
                        },
                        row.mode,
                    )?
                    .context("missing damaged file")?;
                    ensure!(
                        old.extension() == temp.extension(),
                        "conflicting cached format"
                    );
                    fs::rename(&temp, &old)?;
                    platform::sync_dir(&dir)?;
                    file["path"] = json!(old);
                }
                Ok(())
            })();
            if accepted.is_err() {
                let _ = fs::remove_file(temp);
            }
            accepted?;
            Ok(Some(file))
        })();
        match result {
            Ok(Some(file)) => verified.push((file, *asset)),
            Ok(None) => needs_remote = true,
            Err(error) if security_stop(&format!("{error:#}")) => return Err(error),
            Err(error) => {
                failure.get_or_insert(error);
            }
        }
    }
    if needs_remote && failure.is_none() {
        if !security_warning {
            return Ok(None);
        }
        failure = Some(anyhow::anyhow!("inspect Flow before remote recovery"));
    }
    if let Some(error) = failure {
        if verified.is_empty() && !security_warning {
            return Err(error);
        }
        let missing = row
            .items
            .iter()
            .filter(|asset| {
                !verified
                    .iter()
                    .any(|(_, saved)| saved.media_id == asset.media_id)
            })
            .map(|a| a.media_id)
            .collect::<Vec<_>>();
        let files = deliver(verified, None)?;
        let mut report = crate::response(Err(error));
        if report["code"] == "invalid_request" {
            report["code"] = json!("delivery_failed");
        }
        if report["next"].is_null() {
            report["next"] = json!("recover");
        }
        report["id"] = json!(row.id);
        report["state"] = json!("delivery_failed");
        report["delivered"] = json!(files.len());
        report["files"] = json!(files);
        report["missing_ids"] = json!(missing);
        report["submitted"] = json!(false);
        return Err(diagnostics::JobReport(protect(report)).into());
    }
    let files = deliver(verified, out.as_deref()).map_err(|error| {
        if security_warning || error.is::<diagnostics::JobReport>() {
            let mut report = crate::response(Err(error));
            report["id"] = json!(row.id);
            report["submitted"] = json!(false);
            return anyhow::Error::from(diagnostics::JobReport(protect(report)));
        }
        error
    })?;
    let state = delivery(files.len(), row.count);
    let mut result =
        json!({"project":row.project,"state":state,"files":files,"submitted":false,"retry":false});
    if !damaged.is_empty() {
        result["damaged_jobs"] = json!(damaged);
    }
    result = protect(result);
    if args == ["recover"]
        && let Some(generation) = generation
    {
        if let Some(flag) = generation.warning() {
            result[flag] = json!(true);
            result["generation_state"] = json!("submission_uncertain");
        }
        result["id"] = json!(row.id);
        result_counts(&mut result, row.count);
        if matches!(result["state"].as_str(), Some("complete" | "partial")) {
            let saved = (|| -> Result<()> {
                let folder = dir.join("delivery");
                platform::directory().recursive(true).create(&folder)?;
                let mut receipt = result.clone();
                for file in receipt["files"].as_array_mut().unwrap() {
                    let path = Path::new(file["path"].as_str().context("missing delivered path")?);
                    let path = path.canonicalize()?;
                    if out.is_none()
                        && let Some(saved) = prior
                            .iter()
                            .chain(generation.report.iter())
                            .filter_map(|r| r["files"].as_array())
                            .flatten()
                            .filter(|f| {
                                f["media_id"] == file["media_id"] && f["sha256"] == file["sha256"]
                            })
                            .flat_map(|f| [f["external_path"].as_str(), f["path"].as_str()])
                            .flatten()
                            .find(|p| {
                                Path::new(p).is_absolute()
                                    && Path::new(p) != path
                                    && Path::new(p).is_file()
                            })
                    {
                        file["external_path"] = json!(saved);
                    }
                    file["path"] = json!(path);
                }
                receipt["recovered"] = json!(true);
                receipt["generation_digest"] = generation.digest;
                flow::save(&folder, &receipt)
            })();
            drop(recovery);
            if saved.is_err() || batch::recovered(row.id).is_err() {
                result["status_write_failed"] = json!(true);
            }
        }
    }
    Ok(Some(result))
}

pub fn classify_partial(report: &mut Value, items: &[Asset]) {
    if report["state"] != "partial" {
        return;
    }
    let files = report["files"].as_array();
    let missing = items
        .iter()
        .filter(|a| {
            !files.is_some_and(|files| {
                files
                    .iter()
                    .any(|file| file["media_id"] == json!(a.media_id))
            })
        })
        .map(|a| a.media_id)
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        report["delivered"] = json!(files.map_or(0, Vec::len));
        report["state"] = json!("delivery_failed");
        report["code"] = json!("delivery_failed");
        report["next"] = json!("recover");
        report["missing_ids"] = json!(missing);
        report["detail"] = json!("known results still need downloading, recover by job ID");
    }
}

pub fn reconcile_partial(id: Uuid, report: &mut Value) -> Result<()> {
    let row = read_record(id)?;
    row.check_evidence(report)?;
    classify_partial(report, &row.items);
    Ok(())
}

pub fn result_counts(report: &mut Value, count: u8) {
    if report["state"] == "partial" {
        let delivered = report["files"].as_array().map_or(0, Vec::len);
        report["requested"] = json!(count);
        report["delivered"] = json!(delivered);
        report["missing"] = json!(usize::from(count).saturating_sub(delivered));
        if report["code"] != "flow_security_warning" {
            report["code"] = json!("partial");
        }
    }
}

pub fn local(args: &[&str], input: &mut Value) -> Result<Option<Value>> {
    if args == ["library"] {
        return library(input).map(Some);
    }
    fetch(args, input, None)
}

pub fn remote(b: &mut Browser, args: &[&str], input: &mut Value) -> Result<Value> {
    fetch(args, input, Some(b))?.context("no media response")
}

#[test]
fn clip_evidence_can_only_add_details_to_the_same_version() -> Result<()> {
    let (project, id, workflow) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let dir = std::env::temp_dir().join(id.to_string());
    fs::create_dir(&dir)?;
    let mut asset = Asset {
        media_id: Uuid::new_v4(),
        workflow_id: Some(workflow),
        bytes: None,
    };
    record_clip(&dir, id, project, "16:9", asset)?;
    asset.bytes = Some(2048);
    record_clip(&dir, id, project, "16:9", asset)?;
    let original = fs::read(dir.join("media.json"))?;
    assert!(record_clip(&dir, id, Uuid::new_v4(), "16:9", asset).is_err());
    assert!(record_clip(&dir, Uuid::new_v4(), project, "16:9", asset).is_err());
    asset.workflow_id = Some(Uuid::new_v4());
    assert!(record_clip(&dir, id, project, "16:9", asset).is_err());
    assert_eq!(fs::read(dir.join("media.json"))?, original);
    fs::remove_dir_all(&dir)?;
    Ok(())
}
