mod assets;
mod batch;
mod browser;
mod catalog;
mod clips;
mod design;
mod diagnostics;
mod discovery;
mod dispatch;
mod export;
mod flow;
mod job;
mod lifecycle;
mod mcp;
mod project;
mod request;
use job::{Job, parse};
mod media;
mod platform;
#[cfg(target_os = "linux")]
mod worker;
#[cfg(not(target_os = "linux"))]
#[path = "worker_desktop.rs"]
mod worker;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read},
    path::PathBuf,
};
use uuid::Uuid;
const ASPECTS: [&str; 14] = [
    "9:16", "16:9", "1:1", "4:3", "3:4", "8:1", "4:1", "21:9", "3:2", "5:4", "1:8", "1:4", "2:3",
    "4:5",
];
const THINK: [&str; 3] = ["low", "medium", "high"];
const SIZE: [&str; 2] = ["1K", "2K"];
const VIDEO: [&str; 2] = ["360p", "720p"];
fn security_stop(detail: &str) -> bool {
    detail.contains("PUBLIC_ERROR_UNUSUAL_ACTIVITY") || detail.contains("security challenge")
}
const IMAGE_MODEL: &str = "Nano Banana 3";
const VIDEO_MODEL: &str = "Omni 1.2 Flash";
const MODES: [&str; 2] = ["image", "video"];
fn caps(mode: browser::Mode) -> Value {
    json!({
        "version":env!("CARGO_PKG_VERSION"),
        "image":{"model":IMAGE_MODEL,"aspects":ASPECTS,"max_refs":14,"thinking":THINK,"resolution":SIZE},
        "video":{"model":VIDEO_MODEL,"aspects":&ASPECTS[..2],"resolution":VIDEO,
                 "max_credits":request::configured_budget().ok().flatten().unwrap_or(0),"duration":[3,15],"max_refs":7},
        "count":[1,2,3,4],"browser_mode":mode,"browser_reuse":false,"headless":mode==browser::Mode::Headless,"provider":"flow.google.com","live_verified":false,
        "commands":["capabilities","browser pin VERSION","login","logout","open [PROJECT]","stop","clean [--older-than DAYS] [--yes]","uninstall [--keep-media] [--yes]","update [--check]","plan image|video","models image|video PROJECT","projects",
                    "check image|video","image","video","status [--progress] [ID]","mcp","options image|video PROJECT","credits","doctor [live [--deep PROJECT]]","project create",
                    "upload","library","download","recover","upscale plan|options|run","clip edit|extend plan|check|run","design svg|layers",
                    "batch plan|run|start","batch status|cancel|accept-partial ID"]
    })
}
fn hex_digest(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(out, "{b:02x}").unwrap();
    }
    out
}

fn home() -> Result<PathBuf> {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    if let Some(root) = ROOT.get() {
        return Ok(root.clone());
    }
    let root = PathBuf::from(
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .context("home directory missing")?,
    )
    .join(".local/share/gflow-rs");
    crate::platform::directory().recursive(true).create(&root)?;
    #[cfg(windows)]
    platform::protect(&root)?;
    let _ = ROOT.set(root.clone());
    Ok(root)
}
fn run(args: &[&str], mut input: Value) -> Result<Value> {
    if matches!(
        args,
        ["batch", "run" | "start" | "plan"]
            | ["image" | "video" | "upload"]
            | ["project", "create"]
            | ["clip", _, "run"]
            | ["upscale", "run"]
    ) || (matches!(
        args,
        ["plan", _] | ["upscale", "plan"] | ["clip", _, "plan"]
    ) && input.get("id").is_some())
    {
        batch::migrate()?;
    }
    let explicit = input.get("project").is_some();
    request::prepare(args, &mut input)?;
    if matches!(args, ["plan" | "check", "image" | "video"])
        && let Some(wait) = input.as_object_mut().and_then(|v| v.remove("wait"))
    {
        ensure!(wait.is_boolean(), "wait must be boolean");
    }
    if let [kind @ ("image" | "video")] = args
        && let Some(wait) = input
            .as_object_mut()
            .context("expected job")?
            .remove("wait")
        && !wait.as_bool().context("wait must be boolean")?
    {
        return batch::single(kind, input);
    }
    match args {
        ["--version"] => Ok(json!({"version":env!("CARGO_PKG_VERSION")})),
        ["capabilities"] | ["--help"] | [] => Ok(caps(browser::Mode::configured()?)),
        ["plan", mode] => {
            let (j, mut plan) = parse(mode, input, browser::Mode::configured()?)?;
            if let Some(id) = j.id {
                batch::available(id, None)?;
            }
            j.validate_files(&mut Default::default())?;
            let video = *mode == "video";
            plan["requires_live_check"] = json!(true);
            plan["missing_requirements"] = json!(request::missing(video));
            if let Some(path) = &j.out {
                plan[if catalog::directory_target(path) {
                    "out_dir"
                } else {
                    "out_file"
                }] = json!(path);
            }
            if video && j.max_credits == 0 {
                plan["next"] = json!("set_max_credits");
                plan["missing_requirements"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("max_credits"));
            }
            if plan["project"].is_null() {
                let previous = project::previous()?;
                if let Some(id) = previous {
                    j.validate_project(id)?;
                }
                plan["project"] = json!(previous);
            }
            if plan["project"].is_null() && j.bound() {
                plan["missing_requirements"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("project"));
                plan["next"] = json!("specify_project");
            }
            if let Some(out) = &j.out
                && !video
                && !catalog::directory_target(out)
            {
                plan["possible_files"] = json!(catalog::image_targets(out));
            }
            plan["validated"] = json!(plan["missing_requirements"] == json!([]));
            plan["project_source"] = json!(if explicit {
                "request"
            } else if std::env::var_os("GFLOW_RS_PROJECT").is_some() {
                "environment"
            } else if plan["project"].is_null() {
                "none"
            } else {
                "history"
            });
            Ok(plan)
        }
        ["status"] | ["status", "--progress"] => {
            let pointer: Value = serde_json::from_slice(
                &fs::read(home()?.join("last-job/status.json")).context("no recent generation")?,
            )?;
            batch::job_status(
                serde_json::from_value(pointer["id"].clone()).context("missing last job ID")?,
                args.len() == 2,
            )
        }
        ["status", id] => batch::job_status(Uuid::parse_str(id)?, false),
        ["status", "--progress", id] => batch::job_status(Uuid::parse_str(id)?, true),
        ["browser", "pin", target] => browser::pin::approve(target),
        ["login"] => {
            worker::send(&["stop"], Value::Null, None, vec![])?;
            browser::login()
        }
        ["logout"] => lifecycle::logout(),
        ["open"] => browser::open_interactive(None),
        ["open", project] => {
            let id = Uuid::parse_str(project)?;
            ensure!(!id.is_nil(), "empty project ID");
            browser::open_interactive(Some(id))
        }
        ["clean", rest @ ..] => lifecycle::clean(rest),
        ["uninstall", rest @ ..] => lifecycle::uninstall(rest),
        ["update", rest @ ..] => lifecycle::update(rest),
        _ => {
            let mut result = dispatch::route(args, input)?;
            if result["status_write_failed"] == true {
                if result["code"] != "flow_security_warning" {
                    result["code"] = json!("status_write_failed");
                }
                result["detail"] = json!(
                    "result available but status could not be saved, keep the files and do not resubmit"
                );
                return Err(diagnostics::JobReport(result).into());
            }
            Ok(result)
        }
    }
}
fn response(r: Result<Value>) -> Value {
    r.unwrap_or_else(|e| {
        let detail = format!("{e:#}");
        let known = e.downcast_ref::<diagnostics::JobReport>().map(|r| &r.0);
        let code = if let Some(code) = known.and_then(|v| v["code"].as_str()) {
            code
        } else if e.is::<job::InvalidField>() {
            "invalid_request"
        } else if e.is::<project::Missing>() {
            "project_unavailable"
        } else if security_stop(&detail) {
            "flow_security_warning"
        } else if detail.contains("owner login required") {
            "login_required"
        } else if detail.contains("credit_guard") {
            "credit_guard"
        } else if let Some(job) = e.downcast_ref::<diagnostics::JobReport>()
            && let Some(state @ ("submission_uncertain" | "delivery_failed" | "upload_uncertain")) =
                job.0["state"].as_str()
        {
            state
        } else {
            match known.and_then(|v| v["state"].as_str()) {
                Some("refused") => "refused",
                Some("blocked" | "stopped_before_submit") => "failed_before_submit",
                Some("partial") => "partial",
                _ => "invalid_request",
            }
        };
        let mut out = e
            .downcast_ref::<diagnostics::JobReport>()
            .map(|r| r.0.clone())
            .unwrap_or_else(|| json!({}));
        if code == "login_required" {
            out["next"] = json!("login");
            out["command"] = json!("gflow-rs login");
        }
        if code == "project_unavailable" {
            out["command"] = json!("gflow-rs projects");
        }
        out["code"] = json!(code);
        out["detail"] = json!(detail);
        out["retry"] = json!(false);
        out["type"] = json!("about:blank");
        out["title"] = json!("Flow request stopped");
        out
    })
}
fn main() {
    let argv: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = argv.iter().map(String::as_str).collect();
    if args == ["__worker"] {
        if worker::serve().is_err() {
            std::process::exit(1)
        }
        return;
    }
    if let ["__batch", id] = args.as_slice() {
        if batch::background(id).is_err() {
            std::process::exit(1)
        }
        return;
    }
    if args == ["mcp"] {
        mcp::serve();
        return;
    }
    let result = (|| {
        use std::io::IsTerminal;
        if args.iter().any(|arg| matches!(*arg, "--help" | "-h")) {
            if args.first() == Some(&"batch") {
                return Ok(
                    json!({"usage":"gflow-rs batch plan|run|start < jobs.json","example":{"jobs":[{"mode":"image","prompt":"Sunset"}]},"budget":"Set per_video_credits or max_credits per video. The sum must fit the batch and environment caps.","resume":"Use run with the identical manifest and batch ID. Inspect uncertain jobs before taking action.","actions":"status|cancel|accept-partial ID"}),
                );
            }
            if let Some(kind) = args.iter().find(|k| MODES.contains(k)) {
                return Ok(mcp::help(kind, args.first().copied().unwrap_or_default()));
            }
            return Ok(caps(browser::Mode::configured()?));
        }
        let positional = match args.as_slice() {
            ["image" | "video", "--no-wait", prompt] => Some((&args[..1], prompt, false)),
            ["image" | "video", prompt] => Some((&args[..1], prompt, true)),
            ["plan" | "check", "image" | "video", prompt] => Some((&args[..2], prompt, true)),
            _ => None,
        };
        if let Some((command, prompt, wait)) = positional {
            ensure!(
                !prompt.starts_with('-'),
                "unknown option or missing prompt, use JSON for leading dashes"
            );
            if !io::stdin().is_terminal() {
                let mut input = io::stdin().lock();
                let mut buf = [0; 8192];
                let paid = command == ["video"];
                while platform::stdin_ready(paid)? {
                    let n = input.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    ensure!(
                        buf[..n].iter().all(u8::is_ascii_whitespace),
                        "use either a positional prompt or JSON on stdin"
                    );
                }
            }
            return run(command, json!({"prompt":prompt,"wait":wait}));
        }
        let input = if dispatch::takes_json(&args) {
            let optional = dispatch::optional_json(&args);
            let mut raw = Vec::new();
            if !optional || !io::stdin().is_terminal() {
                let max = if args.first() == Some(&"batch") {
                    8 << 20
                } else {
                    262144
                };
                io::stdin().take(max + 1).read_to_end(&mut raw)?;
                ensure!(raw.len() as u64 <= max, "request too large");
            }
            if optional && raw.iter().all(u8::is_ascii_whitespace) {
                json!({})
            } else {
                request::parse_json(&raw).context("expected JSON on stdin")?
            }
        } else {
            Value::Null
        };
        run(&args, input)
    })();
    let failed = result.is_err();
    let output = response(result);
    println!("{output}");
    if output["status_write_failed"] == true {
        std::process::exit(1)
    }
    if (output["state"] == "partial" || output["partial"]["state"] == "partial")
        && !matches!(args.as_slice(), ["status", ..] | ["batch", "status", ..])
    {
        std::process::exit(2)
    }
    if failed {
        std::process::exit(1)
    }
}
