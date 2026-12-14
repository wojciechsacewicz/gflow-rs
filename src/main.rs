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
        "commands":["capabilities","login","stop","plan image|video","models image|video PROJECT","projects",
                    "check image|video","image","video","status [ID]","mcp","options image|video PROJECT","credits","doctor [live [--deep PROJECT]]","project create",
                    "upload","library","download","recover","upscale plan|options|run","clip edit|extend plan|check|run","design svg|layers",
                    "batch plan|run|start","batch status|cancel ID"]
    })
}
fn home() -> Result<PathBuf> {
    let root = PathBuf::from(
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .context("home directory missing")?,
    )
    .join(".local/share/gflow-rs");
    crate::platform::directory().recursive(true).create(&root)?;
    #[cfg(windows)]
    platform::protect(&root)?;
    Ok(root)
}
fn run(args: &[&str], mut input: Value) -> Result<Value> {
    request::prepare(args, &mut input)?;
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
            let (_, mut plan) = parse(mode, input, browser::Mode::configured()?)?;
            if plan["project"].is_null() {
                plan["project"] = json!(project::previous()?);
            }
            Ok(plan)
        }
        ["status"] => {
            let pointer: Value = serde_json::from_slice(
                &fs::read(home()?.join("last-job/status.json")).context("no recent generation")?,
            )?;
            run(
                &[
                    "status",
                    pointer["id"].as_str().context("missing last job ID")?,
                ],
                Value::Null,
            )
        }
        ["status", id] => Ok(serde_json::from_slice(&fs::read(
            home()?
                .join(Uuid::parse_str(id)?.to_string())
                .join("status.json"),
        )?)?),
        ["login"] => {
            worker::send(&["stop"], Value::Null, None)?;
            browser::login()
        }
        _ => dispatch::route(args, input),
    }
}
fn response(r: Result<Value>) -> Value {
    r.unwrap_or_else(|e| {
        let detail = format!("{e:#}");
        let code = if security_stop(&detail) {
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
            "refused"
        };
        let mut out = e
            .downcast_ref::<diagnostics::JobReport>()
            .map(|r| r.0.clone())
            .unwrap_or_else(|| json!({}));
        if code == "login_required" {
            out["next"] = json!("login");
            out["command"] = json!("gflow-rs login");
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
        if matches!(args.as_slice(), ["image" | "video", "--help" | "-h"]) {
            return Ok(
                json!({"usage":"gflow-rs image|video [--no-wait] PROMPT or JSON on stdin","video_budget":"max_credits or GFLOW_RS_VIDEO_BUDGET"}),
            );
        }
        if let [kind @ ("image" | "video"), "--no-wait", prompt] = args.as_slice() {
            return run(&[kind], json!({"prompt":prompt,"wait":false}));
        }
        if let [kind @ ("image" | "video"), prompt] = args.as_slice() {
            ensure!(
                !prompt.starts_with('-'),
                "unknown option or missing prompt, use JSON for leading dashes"
            );
            return run(&[kind], json!({"prompt":prompt}));
        }
        if let ["plan" | "check", "image" | "video", prompt] = args.as_slice() {
            return run(&args[..2], json!({"prompt":prompt}));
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
                serde_json::from_slice(&raw).context("expected JSON on stdin")?
            }
        } else {
            Value::Null
        };
        run(&args, input)
    })();
    let failed = result.is_err();
    println!("{}", response(result));
    if failed {
        std::process::exit(1)
    }
}
