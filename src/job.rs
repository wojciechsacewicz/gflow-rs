use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Job {
    #[serde(skip)]
    pub digests: Vec<String>,
    #[serde(skip)]
    pub(crate) batch_id: Option<Uuid>,
    #[serde(default)]
    pub(crate) project: Uuid,
    pub(crate) prompt: String,
    #[serde(default)]
    pub(crate) model: Option<String>,
    #[serde(default)]
    pub(crate) aspect: Option<String>,
    #[serde(default)]
    pub(crate) resolution: Option<String>,
    #[serde(default)]
    pub(crate) thinking: Option<String>,
    #[serde(default)]
    pub(crate) count: Option<u8>,
    #[serde(default)]
    pub(crate) refs: Vec<PathBuf>,
    #[serde(default)]
    pub(crate) frames: Vec<PathBuf>,
    #[serde(default)]
    pub(crate) duration: Option<u8>,
    #[serde(default)]
    pub(crate) id: Option<Uuid>,
    #[serde(default)]
    pub(crate) max_credits: u32,
    #[serde(default)]
    pub(crate) ref_ids: Vec<Uuid>,
    #[serde(default)]
    pub(crate) frame_ids: Vec<Uuid>,
    #[serde(default)]
    pub(crate) characters: Vec<String>,
    #[serde(default)]
    pub(crate) out: Option<PathBuf>,
}
impl Job {
    pub fn validate_files(
        &self,
        seen: &mut std::collections::HashMap<PathBuf, String>,
    ) -> Result<Vec<String>> {
        self.frames
            .iter()
            .chain(&self.refs)
            .map(|path| {
                if let Some(digest) = seen.get(path) {
                    return Ok(digest.clone());
                }
                let digest = assets::validate_reference(path)?;
                seen.insert(path.clone(), digest.clone());
                Ok(digest)
            })
            .collect()
    }

    pub fn validate_project(&self, project: Uuid) -> Result<()> {
        ensure!(
            !self
                .ref_ids
                .iter()
                .chain(&self.frame_ids)
                .any(|id| *id == project),
            "project ID is not a media ID"
        );
        Ok(())
    }

    pub fn bound(&self) -> bool {
        !self.ref_ids.is_empty() || !self.characters.is_empty() || !self.frame_ids.is_empty()
    }

    fn reference_count(&self) -> usize {
        self.refs.len() + self.ref_ids.len() + self.characters.len()
    }
    fn frame_count(&self) -> usize {
        self.frames.len() + self.frame_ids.len()
    }
}
#[derive(Debug)]
pub struct InvalidField(String);
impl std::fmt::Display for InvalidField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid job field: {}", self.0)
    }
}
impl std::error::Error for InvalidField {}

pub fn decode(input: &Value) -> Result<Job> {
    ensure!(
        !input.get("id").is_some_and(Value::is_null),
        "invalid job id"
    );
    Job::deserialize(input).map_err(|_| {
        if let Some(fields) = input.as_object() {
            for (key, value) in fields {
                let mut item = json!({"prompt":"x"});
                item[key] = value.clone();
                if Job::deserialize(&item).is_err() {
                    let field = if key.len() <= 40
                        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    {
                        key
                    } else {
                        "unknown"
                    };
                    return InvalidField(field.to_owned()).into();
                }
            }
        }
        anyhow::anyhow!("expected a job object with prompt")
    })
}
pub(crate) fn parse(mode: &str, input: Value, browser_mode: browser::Mode) -> Result<(Job, Value)> {
    ensure!(MODES.contains(&mode), "expected image or video");
    let video = mode == "video";
    let auto = input.get("project").is_none();
    let mut j: Job = decode(&input)?;
    ensure!(
        (auto || !j.project.is_nil()) && !j.prompt.trim().is_empty() && j.prompt.len() <= 32000,
        "invalid project or prompt"
    );
    j.prompt = j
        .prompt
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .to_owned();
    if let Some(level) = &mut j.thinking {
        level.make_ascii_lowercase()
    }
    let refs = j.reference_count();
    let frames = j.frame_count();
    ensure!(
        j.id.is_none_or(|id| !id.is_nil())
            && !j.frame_ids.iter().chain(&j.ref_ids).any(Uuid::is_nil),
        "invalid asset or job ID"
    );
    ensure!(
        j.characters.iter().all(|name| !name.trim().is_empty()
            && name.len() <= 150
            && !name.contains(char::is_control)),
        "invalid character name"
    );
    j.validate_project(j.project)?;
    if let Some(name) = &mut j.model {
        *name = request::model(name).to_owned();
        ensure!(
            *name != if video { IMAGE_MODEL } else { VIDEO_MODEL }
                && !matches!(
                    (
                        video,
                        name.split_whitespace()
                            .next()
                            .unwrap_or("")
                            .to_ascii_lowercase()
                            .as_str()
                    ),
                    (false, "veo" | "omni")
                )
                && !(video && name.to_ascii_lowercase().starts_with("nano banana")),
            "model does not match generation mode"
        );
    }
    let model = j
        .model
        .get_or_insert_with(|| if video { VIDEO_MODEL } else { IMAGE_MODEL }.to_owned());
    ensure!(
        !model.trim().is_empty() && model.len() <= 150 && !model.contains(char::is_control),
        "invalid model"
    );
    let aspect = j
        .aspect
        .get_or_insert_with(|| if video { "16:9" } else { "1:1" }.into());
    ensure!(
        ASPECTS[..if video { 2 } else { 14 }].contains(&aspect.as_str()),
        "invalid aspect, choose one of {}",
        ASPECTS[..if video { 2 } else { 14 }].join(", ")
    );
    let count = *j.count.get_or_insert(1);
    ensure!((1..=4).contains(&count), "invalid count, expected 1 to 4");
    if video {
        ensure!(
            j.thinking.is_none()
                && frames <= 2
                && (j.frames.is_empty() || j.frame_ids.is_empty())
                && (frames == 0 || refs == 0),
            "invalid video options"
        );
        ensure!(
            (3..=15).contains(j.duration.get_or_insert(4))
                && (frames != 2 || j.duration <= Some(10)),
            "invalid duration, expected 3 to 15 seconds or 3 to 10 for two frames"
        );
        ensure!(
            refs == 0 || !model.to_lowercase().contains("veo") || j.duration == Some(8),
            "Veo references require 8 seconds"
        );
    } else {
        ensure!(
            frames == 0 && j.duration.is_none() && j.max_credits == 0,
            "video-only option"
        );
        ensure!(
            j.thinking
                .as_ref()
                .is_none_or(|t| THINK.contains(&t.as_str())),
            "invalid thinking, expected low, medium or high"
        );
    }
    if let Some(size) = &mut j.resolution {
        if video {
            size.make_ascii_lowercase()
        } else {
            size.make_ascii_uppercase()
        }
    }
    ensure!(
        j.resolution
            .as_ref()
            .is_none_or(|s| if video { VIDEO } else { SIZE }.contains(&s.as_str())),
        "invalid resolution, expected {}",
        if video { "360p or 720p" } else { "1K or 2K" }
    );
    ensure!(refs <= if video { 7 } else { 14 }, "too many references");

    for (key, paths) in [("refs", &mut j.refs), ("frames", &mut j.frames)] {
        for (index, path) in paths.iter_mut().enumerate() {
            *path = path
                .canonicalize()
                .with_context(|| format!("missing reference at {key}[{index}]"))?;
        }
    }
    catalog::check_destination(j.out.as_deref(), count, video)?;
    let mut plan = json!({
        "mode":mode,"browser_mode":browser_mode,"project":j.project,"model":model,"aspect":aspect,"count":count,
        "resolution":j.resolution,"thinking":j.thinking,"duration":j.duration,
        "refs":refs,"frames":frames,"max_credits":j.max_credits,"submitted":false
    });
    if auto {
        plan["project"] = Value::Null;
    }
    Ok((j, plan))
}
