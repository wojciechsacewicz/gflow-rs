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
const PAUSED: &str = "generation paused, owner review required";
fn paused() -> Result<bool> {
    home()?.join("paused").try_exists().map_err(Into::into)
}
fn pause(reason: &str) -> Result<()> {
    let mut file = fs::File::create(home()?.join("paused"))?;
    io::Write::write_all(&mut file, reason.as_bytes())?;
    file.sync_all()?;
    Ok(())
}
const IMAGE_MODEL: &str = "Nano Banana 3";
const VIDEO_MODEL: &str = "Omni 1.2 Flash";
const MODES: [&str; 2] = ["image", "video"];
fn budget() -> u32 {
    std::env::var("GFLOW_RS_VIDEO_BUDGET")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}
fn caps(mode: browser::Mode) -> Value {
    json!({
        "version":env!("CARGO_PKG_VERSION"),
        "image":{"model":IMAGE_MODEL,"aspects":ASPECTS,"max_refs":14,"thinking":THINK,"resolution":SIZE},
        "video":{"model":VIDEO_MODEL,"aspects":&ASPECTS[..2],"resolution":VIDEO,
                 "max_credits":budget(),"duration":[3,15],"max_refs":7},
        "count":[1,2,3,4],"generation_paused":paused().unwrap_or(true),"browser_mode":mode,"browser_reuse":false,"headless":mode==browser::Mode::Headless,"provider":"flow.google.com","live_verified":false,
        "commands":["capabilities","login","stop","resume","plan image|video","models image|video PROJECT","projects",
                    "check image|video","image","video","status ID","mcp","options image|video PROJECT","credits","doctor [live [--deep PROJECT]]","project create",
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
fn run(args: &[&str], input: Value) -> Result<Value> {
    match args {
        ["--version"] => Ok(json!({"version":env!("CARGO_PKG_VERSION")})),
        ["capabilities"] | ["--help"] | [] => Ok(caps(browser::Mode::configured()?)),
        ["plan", mode] => Ok(parse(mode, input, browser::Mode::configured()?)?.1),
        ["status", id] => Ok(serde_json::from_slice(&fs::read(
            home()?
                .join(Uuid::parse_str(id)?.to_string())
                .join("status.json"),
        )?)?),
        ["resume"] => {
            use std::io::IsTerminal;
            ensure!(
                io::stdin().is_terminal() && io::stderr().is_terminal(),
                "owner terminal required"
            );
            ensure!(paused()?, "no active pause");
            eprintln!(
                "Confirm you reviewed the warning with Google and Flow works normally. Type RESUME to allow future jobs."
            );
            let mut answer = String::new();
            io::stdin().read_line(&mut answer)?;
            ensure!(answer.trim() == "RESUME", "pause preserved");
            fs::remove_file(home()?.join("paused"))?;
            Ok(json!({"generation_paused":false,"submitted":false}))
        }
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
        let code = if detail.contains(PAUSED) || security_stop(&detail) {
            "generation_paused"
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
