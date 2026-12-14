use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Job {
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
    pub(crate) fn has_attachments(&self) -> bool {
        self.reference_count() + self.frame_count() > 0
    }

    fn reference_count(&self) -> usize {
        self.refs.len() + self.ref_ids.len() + self.characters.len()
    }
    fn frame_count(&self) -> usize {
        self.frames.len() + self.frame_ids.len()
    }
}
pub(crate) fn parse(mode: &str, input: Value, browser_mode: browser::Mode) -> Result<(Job, Value)> {
    ensure!(MODES.contains(&mode), "expected image or video");
    let video = mode == "video";
    let auto = input.get("project").is_none();
    let mut j: Job = serde_json::from_value(input)
        .map_err(|_| anyhow::anyhow!("invalid job fields or types"))?;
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
    ensure!(
        j.ref_ids
            .iter()
            .chain(&j.frame_ids)
            .all(|id| *id != j.project),
        "project ID is not a media ID"
    );
    if let Some(name) = &mut j.model {
        *name = request::model(name).to_owned();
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
        "invalid aspect"
    );
    let count = *j.count.get_or_insert(1);
    ensure!((1..=4).contains(&count), "invalid count");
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
            "invalid duration"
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
            "invalid thinking"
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
        "invalid resolution"
    );
    ensure!(refs <= if video { 7 } else { 14 }, "too many references");
    for path in j.refs.iter_mut().chain(&mut j.frames) {
        *path = path.canonicalize().context("missing reference")?;
        ensure!(
            path.is_file() && path.metadata()?.len() <= 32 * 1024 * 1024,
            "invalid reference"
        );
        let mut head = [0; 12];
        fs::File::open(&path)?.read_exact(&mut head)?;
        ensure!(
            head.starts_with(b"\x89PNG\r\n\x1a\n")
                || head.starts_with(b"\xff\xd8\xff")
                || (&head[..4] == b"RIFF" && &head[8..] == b"WEBP"),
            "expected PNG, JPEG or WebP"
        );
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
    if video && j.max_credits == 0 {
        plan["next"] = json!("set_max_credits");
    }
    Ok((j, plan))
}
