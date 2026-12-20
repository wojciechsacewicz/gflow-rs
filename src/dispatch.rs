use super::*;
use browser::{Browser, Mode};
use std::time::Instant;

pub fn takes_json(args: &[&str]) -> bool {
    matches!(
        args,
        ["image" | "video" | "upload" | "library" | "download" | "recover"]
            | ["plan" | "check" | "upscale" | "design", _]
            | ["project", "create"]
            | ["batch", "start" | "plan" | "run"]
            | ["clip", _, _]
            | ["options", _, _]
    )
}
pub fn optional_json(args: &[&str]) -> bool {
    matches!(args, ["options", _, _] | ["library"])
}
fn field_id(input: &Value, key: &str) -> Result<Uuid> {
    let id =
        Uuid::parse_str(input[key].as_str().context("missing UUID")?).context("invalid UUID")?;
    ensure!(!id.is_nil(), "empty UUID");
    Ok(id)
}

fn fresh(input: &Value) -> Result<()> {
    let id = field_id(input, "id")?;
    ensure!(
        !home()?.join(id.to_string()).try_exists()?,
        "duplicate job id, use status"
    );
    Ok(())
}

pub fn route(args: &[&str], input: Value) -> Result<Value> {
    route_owned(args, input, None, vec![])
}

pub fn row(mode: &str, input: Value, batch_id: Uuid, digests: Vec<String>) -> Result<Value> {
    ensure!(MODES.contains(&mode), "unknown batch row mode");
    route_owned(&[mode], input, Some(batch_id), digests)
}

fn route_owned(
    args: &[&str],
    mut input: Value,
    owner: Option<Uuid>,
    mut digests: Vec<String>,
) -> Result<Value> {
    match args {
        ["batch", ..] => return batch::run(args, input),
        ["design", action] => return design::run(action, input),
        ["upscale", "plan"] => return export::plan(&input),
        ["clip", action, "plan"] => return clips::plan(action, &input),
        ["doctor"] => return doctor(),
        ["download" | "library" | "recover"] => {
            if let Some(result) = catalog::local(args, &mut input)? {
                return Ok(result);
            }
            ensure!(args != ["library"], "no local library");
        }
        ["stop"] => return worker::send(args, input, owner, digests),
        _ => {}
    }
    let cwd = std::env::current_dir()?;
    for field in ["out", "path"] {
        if let Some(val) = input[field].as_str() {
            ensure!(!val.is_empty(), "empty path");
            input[field] = json!(cwd.join(val));
        }
    }
    for key in ["refs", "frames"] {
        if let Some(paths) = input.get_mut(key).and_then(Value::as_array_mut) {
            for path in paths {
                if let Some(name) = path.as_str() {
                    *path = json!(cwd.join(name))
                }
            }
        }
    }
    let op = Operation::prepare(args, &input, Mode::configured()?, owner)?;
    if owner.is_none()
        && let Operation::Generate { job, .. } = &op
    {
        digests = job.validate_files(&mut Default::default())?;
        if job.bound() {
            input["project"] = json!(job.project);
        }
    }
    if args == ["upload"] {
        digests.push(assets::validate_upload(&input)?);
    }
    if matches!(args, ["image" | "video"] | ["upscale", "run"])
        && let Some(path) = input["out"].as_str()
    {
        catalog::preflight_output(std::path::Path::new(path))?;
    }
    let id = input.get("id").cloned();
    worker::send(args, input, owner, digests).map_err(|error| {
        if let Some(id) = id {
            let mut report = response(Err(error));
            if report["code"] == "invalid_request" && owner.is_some() {
                report["code"] = json!("failed_before_submit");
            }
            report["id"] = id;
            diagnostics::JobReport(report).into()
        } else {
            error
        }
    })
}

enum Operation {
    Projects,
    Discover(Option<Uuid>),
    Balance,
    Models(Uuid),
    Generate {
        job: Box<Job>,
        plan: Value,
        submit: bool,
    },
    Export(Uuid, bool),
    Upload(Uuid),
    Fetch(Uuid),
    Clip(Uuid, bool),
}

impl Operation {
    fn prepare(args: &[&str], input: &Value, mode: Mode, owner: Option<Uuid>) -> Result<Self> {
        let project = || field_id(input, "project");
        let op = match args {
            ["projects"] => Self::Projects,
            ["models", kind, id] if MODES.contains(kind) => {
                let id = Uuid::parse_str(id)?;
                ensure!(!id.is_nil(), "empty project ID");
                Self::Models(id)
            }
            ["options", _, id] | ["doctor", "live", "--deep", id] => {
                discovery::validate(args, input)?;
                Self::Discover(Some(Uuid::parse_str(id)?))
            }
            ["doctor", "live"] | ["credits"] | ["project", "create"] => {
                discovery::validate(args, input)?;
                if args == ["project", "create"] {
                    batch::ensure_owner(field_id(input, "id")?, None)?;
                }
                if args == ["credits"] {
                    Self::Balance
                } else {
                    Self::Discover(None)
                }
            }
            ["upload"] => {
                assets::validate_upload_fields(input)?;
                batch::ensure_owner(field_id(input, "id")?, None)?;
                Self::Upload(project()?)
            }
            ["download" | "recover"] => Self::Fetch(project()?),
            ["upscale", action @ ("run" | "options")] => {
                let submit = *action == "run";
                export::preflight(input, submit)?;
                Self::Export(project()?, submit)
            }
            [
                "clip",
                action @ ("extend" | "edit"),
                verb @ ("run" | "check"),
            ] => {
                let submit = *verb == "run";
                clips::plan(action, input)?;
                if submit {
                    fresh(input)?;
                    batch::ensure_owner(field_id(input, "id")?, None)?;
                    let cap = input["max_credits"].as_u64().unwrap_or(0);
                    ensure!(cap > 0, "credit_guard");
                }
                Self::Clip(project()?, submit)
            }
            ["check", kind] | [kind] if MODES.contains(kind) => {
                let submit = args.len() == 1;
                if submit {
                    fresh(input)?;
                }
                let (mut job, plan) = parse(kind, input.clone(), mode)?;
                if job.bound() && job.project.is_nil() {
                    let resolved = match owner {
                        Some(batch_id) => batch::default_project(batch_id)?,
                        None => project::previous()?,
                    }
                    .context("no previous project, specify an existing project")?;
                    job.validate_project(resolved)?;
                    job.project = resolved;
                }
                if submit {
                    batch::ensure_owner(field_id(input, "id")?, owner)?;
                    job.batch_id = owner;
                }
                if submit && *kind == "video" {
                    ensure!(
                        job.max_credits > 0,
                        "credit_guard: set max_credits or GFLOW_RS_VIDEO_BUDGET"
                    );
                }
                Self::Generate {
                    job: Box::new(job),
                    plan,
                    submit,
                }
            }
            _ => bail!("use gflow-rs --help"),
        };
        if matches!(
            args,
            ["image" | "video"] | ["clip", _, "run"] | ["upscale", "run"]
        ) {
            request::require_tools(
                args[0] == "video" || args[0] == "clip" || input["mode"] == "video",
            )?;
        }
        Ok(op)
    }

    fn open(&self, mode: Mode) -> Result<Browser> {
        let project = match self {
            Self::Projects => None,
            Self::Balance => return Browser::credits(mode),
            Self::Discover(id) => *id,
            Self::Generate { job, submit, .. } if job.project.is_nil() => {
                return project::open(mode, *submit, job.bound(), job.batch_id);
            }
            Self::Generate { job, .. } => Some(job.project),
            Self::Export(id, _)
            | Self::Upload(id)
            | Self::Models(id)
            | Self::Fetch(id)
            | Self::Clip(id, _) => Some(*id),
        };
        Browser::open(project, mode)
    }
}

pub fn execute(
    args: &[&str],
    mut input: Value,
    mode: Mode,
    session: &mut Option<Browser>,
    owner: Option<Uuid>,
    digests: Vec<String>,
) -> Result<Value> {
    let start = Instant::now();
    if matches!(args, ["download" | "recover"])
        && let Some(local) = catalog::local(args, &mut input)?
    {
        return Ok(local);
    }
    let op = Operation::prepare(args, &input, mode, owner)?;
    let b = session.insert(op.open(mode).map_err(|error| {
        let mut report = response(Err(error));
        if report["code"] == "invalid_request" {
            report["code"] = json!("failed_before_submit");
        }
        report["submitted"] = json!(false);
        diagnostics::JobReport(report)
    })?);
    let mut result = match op {
        Operation::Projects => b.action("projects", &json!({}))?,
        Operation::Discover(_) | Operation::Balance => discovery::run(b, args, &input)?,
        Operation::Models(id) => {
            let models = b.action("models", &json!({"project":id,"mode":args[1]}))?;
            flow::escape(b)?;
            flow::close_settings(b)?;
            models
        }
        Operation::Generate {
            mut job,
            mut plan,
            submit,
        } => {
            let id = b.project.context("missing generation project")?;
            job.project = id;
            job.digests = digests;
            plan["project"] = json!(id);
            let mut result = flow::execute(b, *job, plan, submit, start)?;
            if submit && result["state"] == "complete" && project::remember(id).is_err() {
                result["warning"] = json!("could not save last project");
            }
            result
        }
        Operation::Export(_, submit) => export::run(b, &input, submit)?,
        Operation::Upload(_) => {
            assets::upload(b, &input, digests.first().context("missing upload digest")?)?
        }
        Operation::Fetch(_) => catalog::remote(b, args, &mut input)?,
        Operation::Clip(_, submit) => clips::run(b, args[1], &input, submit)?,
    };
    ensure!(result.is_object(), "invalid operation result");
    result["browser_mode"] = json!(mode);
    result["warm"] = json!(false);
    result["elapsed_ms"] = json!(start.elapsed().as_millis());
    Ok(result)
}

fn doctor() -> Result<Value> {
    use crate::platform::available;
    let mode = Mode::configured()?;
    let root = home()?;
    let profile = root.join("profile");
    let display = !cfg!(target_os = "linux")
        || mode == Mode::Headless
        || (available("Xvfb") && available("xauth") && available("/usr/bin/xvfb-run"));
    let private = crate::platform::private(&root)?;
    let lock = platform::file()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("lock"))?;
    let busy = profile.join("SingletonLock").is_symlink() || lock.try_lock().is_err();
    let pin = browser::pin::resolve(&root, private && !busy, None);
    let chrome = pin.is_ok();
    let next = if !private {
        "check_permissions"
    } else if !chrome {
        "set_browser"
    } else if !display {
        "use_headless"
    } else if busy {
        "wait"
    } else if !profile.is_dir() {
        "login"
    } else {
        "doctor_live"
    };
    let mut result = json!({"version":env!("CARGO_PKG_VERSION"),"browser_mode":mode,
        "chrome":chrome,"display":display,"profile_present":profile.is_dir(),
        "profile_busy":busy,"private_home":private,"next":next,
        "curl":available("curl"),"ffprobe":available("ffprobe"),
        "session_checked":false,"live_verified":false});
    match pin {
        Ok(pin) => result["chrome_version"] = json!(pin.version),
        Err(error) => result["chrome_error"] = json!(error.to_string()),
    }
    if next == "login" {
        result["command"] = json!("gflow-rs login");
    }
    Ok(result)
}
