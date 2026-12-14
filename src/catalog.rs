use super::*;
use browser::Browser;
use serde::Serialize;
use std::{io::Write, path::Path};

pub(crate) mod attribution;
mod output;
mod remote;
pub use output::{
    check_destination, deliver, delivery, directory_target, output_parent, prepare_output, publish,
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
    crate::platform::sync_dir(dir)?;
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
    project: Uuid,
    media_id: Uuid,
    mode: Option<Kind>,
    aspect: Option<String>,
    out: Option<PathBuf>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recover {
    project: Uuid,
    id: Uuid,
    out: Option<PathBuf>,
}

fn jobs(project: Option<Uuid>) -> Result<Vec<Record>> {
    let mut rows = Vec::new();
    for entry in fs::read_dir(home()?)? {
        let entry = entry?;
        let Ok(id) = Uuid::parse_str(&entry.file_name().to_string_lossy()) else {
            continue;
        };
        if !entry.file_type()?.is_dir() || !entry.path().join("media.json").try_exists()? {
            continue;
        }
        let row = read_record(id)?;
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
    for row in jobs(query.project)? {
        let dir = home()?.join(row.id.to_string());
        for asset in row.items {
            let path = cached(&dir, asset, row.mode)?;
            items.push(json!({"id":row.id,"project":row.project,"mode":row.mode,"aspect":row.aspect,"media_id":asset.media_id,"workflow_id":asset.workflow_id,"path":path}));
        }
    }
    Ok(json!({"items":items}))
}

struct Fetch {
    dir: PathBuf,
    record: Record,
    out: Option<PathBuf>,
}

fn request(args: &[&str], input: &Value) -> Result<Fetch> {
    match args {
        ["recover"] => {
            let query: Recover = serde_json::from_value(input.clone())?;
            let row = read_record(query.id)?;
            ensure!(query.project == row.project, "wrong project for job");

            Ok(Fetch {
                dir: home()?.join(row.id.to_string()),
                record: row,
                out: query.out,
            })
        }
        ["download"] => {
            let query: Download = serde_json::from_value(input.clone())?;
            ensure!(
                !query.project.is_nil() && !query.media_id.is_nil(),
                "invalid media request"
            );

            let mut rows = jobs(Some(query.project))?
                .into_iter()
                .filter_map(|mut row| {
                    row.items.retain(|i| i.media_id == query.media_id);
                    row.count = 1;
                    (!row.items.is_empty()).then_some(row)
                });
            if let Some(row) = rows.next() {
                ensure!(
                    rows.next().is_none(),
                    "multiple versions, use recover with a job ID"
                );
                ensure!(
                    query.mode.is_none_or(|m| m == row.mode)
                        && query.aspect.is_none_or(|a| a == row.aspect),
                    "media request conflicts with catalog"
                );
                return Ok(Fetch {
                    dir: home()?.join(row.id.to_string()),
                    record: row,
                    out: query.out,
                });
            }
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
                query.project.to_string(),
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
                project: query.project,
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
                out: query.out,
            })
        }
        _ => bail!("unknown catalog operation"),
    }
}

fn fetch(args: &[&str], input: &Value, mut browser: Option<&mut Browser>) -> Result<Option<Value>> {
    let Fetch {
        dir,
        record: row,
        out,
    } = request(args, input)?;
    check_destination(out.as_deref(), row.count, row.mode.is_video())?;
    let mut verified = vec![];
    for asset in &row.items {
        let file = if let Some(source) = cached(&dir, *asset, row.mode)? {
            let mut checked = media::inspect(&source, &row.aspect, row.mode.is_video())?;
            ensure!(
                source.extension().and_then(|v| v.to_str()) == checked["ext"].as_str(),
                "cached format mismatch"
            );
            checked["path"] = json!(source);
            checked
        } else {
            let Some(b) = browser.as_deref_mut() else {
                return Ok(None);
            };
            ensure!(b.project == Some(row.project), "project mismatch");
            let source = remote::locate(b, &row, *asset)?;
            fs::create_dir_all(&dir)?;
            media::save_result(
                b,
                &source.url,
                &dir.join(format!("{}.part", asset.media_id)),
                &row.aspect,
                row.mode.is_video(),
                source.bytes,
            )?
        };
        verified.push((file, *asset))
    }
    let files = deliver(verified, out.as_deref())?;
    let state = delivery(files.len(), row.count);
    Ok(Some(
        json!({"project":row.project,"state":state,"files":files,"submitted":false,"retry":false}),
    ))
}

pub fn local(args: &[&str], input: &Value) -> Result<Option<Value>> {
    if args == ["library"] {
        return library(input).map(Some);
    }
    fetch(args, input, None)
}

pub fn remote(b: &mut Browser, args: &[&str], input: &Value) -> Result<Value> {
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

pub fn infer_project(action: &str, input: &Value) -> Result<Uuid> {
    if action == "recover" {
        return Ok(read_record(serde_json::from_value(input["id"].clone())?)?.project);
    }
    let id: Uuid = serde_json::from_value(input["media_id"].clone())?;
    let mut matches = jobs(None)?
        .into_iter()
        .filter(|row| row.items.iter().any(|a| a.media_id == id));
    let project = matches
        .next()
        .context("uncatalogued media requires project")?
        .project;
    ensure!(
        matches.all(|row| row.project == project),
        "multiple projects, specify project"
    );
    Ok(project)
}
