use super::*;
use std::io::BufRead;

struct Tool {
    name: &'static str,
    description: &'static str,
    fields: &'static str,
    required: &'static str,
}

const JOB: &str = "project id prompt model aspect resolution thinking count duration max_credits refs frames ref_ids frame_ids characters out out_file out_dir";
const fn tool(
    name: &'static str,
    description: &'static str,
    fields: &'static str,
    required: &'static str,
) -> Tool {
    Tool {
        name,
        description,
        fields,
        required,
    }
}
const TOOLS: &[Tool] = &[
    tool(
        "capabilities",
        "Read models, limits and supported commands.",
        "",
        "",
    ),
    tool(
        "doctor",
        "Check setup and guide the owner through next. For login, offer gflow-rs login in a terminal. Set live to verify Flow, add project to inspect controls.",
        "live project",
        "",
    ),
    tool("projects", "Read visible project IDs.", "", ""),
    tool(
        "project_create",
        "Create and name a project once.",
        "id name",
        "name",
    ),
    tool("credits", "Read the Flow credit balance.", "", ""),
    tool(
        "models",
        "Read model names from the project menu.",
        "mode project",
        "mode project",
    ),
    tool(
        "options",
        "Read settings for a model. Set references for video ingredients.",
        "mode project model references",
        "mode project",
    ),
    tool("plan", "Validate a job offline.", "mode", "mode prompt"),
    tool(
        "check",
        "Apply settings and read a quote without attaching files or submitting.",
        "mode",
        "mode prompt",
    ),
    tool(
        "image",
        "Submit once, only at zero credits. Use status after a lost reply.",
        "",
        "prompt",
    ),
    tool(
        "video",
        "Submit once within the owner's video budget.",
        "",
        "prompt",
    ),
    tool(
        "status",
        "Read a saved job or the latest generation. With progress=true skip file verification and omit paths.",
        "id progress",
        "",
    ),
    tool(
        "upload",
        "Upload a local image to the selected project.",
        "project id path",
        "project path",
    ),
    tool("library", "List locally recorded media IDs.", "project", ""),
    tool(
        "download",
        "Retrieve media by project and ID. Supply mode and aspect for uncatalogued IDs.",
        "project media_id mode aspect out out_file out_dir",
        "media_id",
    ),
    tool(
        "recover",
        "Retrieve known results without resubmitting a job.",
        "project id out out_file out_dir repair",
        "id",
    ),
    tool(
        "upscale",
        "Plan, inspect available exports or run a single size. Plan and run require resolution.",
        "action mode project media_id id resolution max_credits out out_file out_dir allow_unpriced",
        "action mode project media_id",
    ),
    tool(
        "batch",
        "Plan jobs with a total credit cap. Use start for background work. Run blocks this connection. Status, cancel and accept-partial take only id.",
        "action id max_credits per_video_credits jobs",
        "action",
    ),
    tool(
        "clip",
        "Plan, check or submit one video edit or extension.",
        "action phase project media_id prompt duration id max_credits",
        "action phase project media_id prompt",
    ),
    tool(
        "design",
        "Local PNG layers to SVG, or embedded PNGs from SVG. No generation.",
        "action source layers out",
        "action out",
    ),
];

fn schema(key: &str, name: &str) -> Value {
    match key {
        "mode" => json!({"type":"string","enum":MODES}),
        "id" | "project" | "media_id" => json!({"type":"string","format":"uuid"}),
        "max_credits" | "per_video_credits" | "duration" | "count" => {
            json!({"type":"integer","minimum":0})
        }
        "allow_unpriced" => {
            json!({"type":"boolean","description":"Only with owner approval for an included export lacking a quote. Never for 4K video."})
        }
        "repair" | "wait" | "live" | "references" | "progress" => json!({"type":"boolean"}),
        "refs" | "frames" | "characters" | "layers" => {
            json!({"type":"array","items":{"type":"string"}})
        }
        "ref_ids" | "frame_ids" => {
            json!({"type":"array","items":{"type":"string","format":"uuid"}})
        }
        "jobs" => {
            json!({"type":"array","minItems":1,"items":object("row","mode","mode prompt")})
        }
        "action" => json!({"type":"string","enum":match name {
            "upscale"=> &["plan","options","run"][..],
            "clip"=> &["edit","extend"],
            "design"=> &["svg","layers"],
            "batch"=> &["plan","run","start","status","cancel","accept-partial"],
            _=>unreachable!()
        }}),
        "phase" => json!({"type":"string","enum":["plan","check","run"]}),
        _ => json!({"type":"string"}),
    }
}
fn object(name: &str, fields: &str, required: &str) -> Value {
    let job = if matches!(name, "row" | "plan" | "check" | "image" | "video") {
        JOB
    } else {
        ""
    };
    let mut props = json!({});
    for key in fields.split_whitespace().chain(job.split_whitespace()) {
        props[key] = schema(key, name)
    }
    let mut shape = json!({"type":"object","required":required.split_whitespace().collect::<Vec<_>>(),"additionalProperties":false});
    if matches!(name, "image" | "video" | "plan" | "check") {
        props["wait"] = schema("wait", name);
    }
    shape["properties"] = props;
    shape
}

pub fn help(kind: &str, action: &str) -> Value {
    let schema = object(kind, "", "prompt");
    let video = kind == "video";
    let fields = schema["properties"]
        .as_object()
        .unwrap()
        .keys()
        .filter(|k| match k.as_str() {
            "thinking" => !video,
            "duration" | "frames" | "frame_ids" | "max_credits" => video,
            _ => true,
        })
        .collect::<Vec<_>>();
    let command = match action {
        "plan" | "check" => format!("{action} {kind}"),
        _ => format!("{kind} [--no-wait]"),
    };
    let mut example = json!({"prompt":"Dawn","out_dir":"renders"});
    if video {
        example["max_credits"] = json!(1);
    }
    let mut options = caps(browser::Mode::Headless)[kind].clone();
    if video {
        options.as_object_mut().unwrap().remove("max_credits");
        options["budget"] = json!("approved max_credits or GFLOW_RS_VIDEO_BUDGET");
    }
    options["count"] = json!([1, 2, 3, 4]);
    options["scope"] = json!(match action {
        "plan" => "offline only, verify availability in Flow",
        "check" => "live settings and quote, no attachments or submission",
        _ => "submits once",
    });
    json!({"usage":format!("gflow-rs {command} PROMPT or JSON on stdin"),"required":["prompt"],"fields":fields,"options":options,"example":example})
}
fn tools() -> Value {
    let mut result = json!({});
    result["tools"] = Value::Array(
        TOOLS
            .iter()
            .map(|t| {
                let mut item = json!({"name":t.name,"description":t.description});
                item["inputSchema"] = object(t.name, t.fields, t.required);
                item
            })
            .collect(),
    );
    result
}

fn call(tool: &Tool, mut input: Value) -> Result<Value> {
    if input.is_null() {
        input = json!({})
    }
    let args = input.as_object_mut().context("expected arguments")?;
    let name = tool.name;
    let shape = object(name, tool.fields, tool.required);
    for (key, v) in args.iter() {
        let field = &shape["properties"][key];
        ensure!(!field.is_null(), "unknown argument");
        if let Some(allowed) = field["enum"].as_array() {
            ensure!(allowed.contains(v), "invalid {key}");
        }
    }
    for key in tool.required.split_whitespace() {
        ensure!(args.contains_key(key), "missing {key}");
    }
    let take = |map: &mut serde_json::Map<String, Value>, key: &str| -> Result<String> {
        map.remove(key)
            .and_then(|v| v.as_str().map(str::to_owned))
            .with_context(|| format!("expected {key}"))
    };
    let mut argv = vec![name.to_owned()];
    match name {
        "project_create" => argv = vec!["project".into(), "create".into()],
        "models" | "options" | "plan" | "check" => {
            argv.push(take(args, "mode")?);
            if matches!(name, "models" | "options") {
                argv.push(take(args, "project")?)
            }
        }
        "status" => {
            if let Some(progress) = args.remove("progress")
                && progress.as_bool().context("expected boolean progress")?
            {
                argv.push("--progress".into());
            }
            if args.contains_key("id") {
                argv.push(take(args, "id")?);
            }
        }
        "doctor" => {
            if let Some(live) = args.remove("live")
                && live.as_bool().context("expected boolean live")?
            {
                argv.push("live".into());
                if args.contains_key("project") {
                    argv.push("--deep".into());
                    argv.push(take(args, "project")?);
                }
            } else {
                ensure!(!args.contains_key("project"), "project requires live=true");
            }
        }
        "batch" | "design" | "upscale" | "clip" => {
            argv.push(take(args, "action")?);
            if name == "clip" {
                argv.push(take(args, "phase")?);
            }
            if name == "batch" && matches!(argv[1].as_str(), "status" | "cancel" | "accept-partial")
            {
                argv.push(take(args, "id")?);
                ensure!(args.is_empty(), "only batch ID expected");
            }
        }
        _ => {}
    }
    run(&argv.iter().map(String::as_str).collect::<Vec<_>>(), input)
}
fn reply(msg: Value) -> Option<Value> {
    let id = msg.get("id")?;
    let result = match msg["method"].as_str() {
        Some("initialize") => {
            json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"gflow-rs","version":env!("CARGO_PKG_VERSION")}})
        }
        Some("ping") => json!({}),
        Some("tools/list") => tools(),
        Some("tools/call") => {
            let name = msg["params"]["name"].as_str().unwrap_or("");
            let Some(tool) = TOOLS.iter().find(|t| t.name == name) else {
                return Some(
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"Unknown tool"}}),
                );
            };
            let r = call(tool, msg["params"]["arguments"].clone());
            json!({"isError":r.is_err() || r.as_ref().is_ok_and(|v|v["status_write_failed"]==true) || !(name=="status" || name=="batch" && msg["params"]["arguments"]["action"]=="status") && r.as_ref().is_ok_and(|v|v["state"]=="partial"),"content":[{"type":"text","text":response(r).to_string()}]})
        }
        _ => {
            return Some(
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}}),
            );
        }
    };
    let mut reply = json!({"jsonrpc":"2.0","id":id});
    reply["result"] = result;
    Some(reply)
}
pub fn serve() {
    const MAX: u64 = (8 << 20) + 4096;
    let mut input = io::stdin().lock();
    loop {
        let mut line = Vec::new();
        let Ok(1..) = input.by_ref().take(MAX + 1).read_until(b'\n', &mut line) else {
            break;
        };
        if line.len() as u64 > MAX {
            if !line.ends_with(b"\n") && input.skip_until(b'\n').is_err() {
                break;
            }
            println!(
                "{}",
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"Request too large"}})
            );
            continue;
        }
        match request::parse_json(&line) {
            Ok(msg) => {
                if let Some(v) = reply(msg) {
                    println!("{v}")
                }
            }
            Err(_) => println!(
                "{}",
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}})
            ),
        }
    }
}
