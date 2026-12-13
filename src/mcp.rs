use super::*;
use std::io::BufRead;

struct Tool {
    name: &'static str,
    description: &'static str,
    fields: &'static str,
    required: &'static str,
}

const JOB: &str = "project id prompt model aspect resolution thinking count duration max_credits refs frames ref_ids frame_ids characters out";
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
        "Create and name a project once. Requires an unused job ID.",
        "id name",
        "id name",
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
    tool(
        "plan",
        "Validate a job offline.",
        "mode",
        "mode project prompt",
    ),
    tool(
        "check",
        "Apply settings and read a quote without attaching files or submitting.",
        "mode",
        "mode project prompt",
    ),
    tool(
        "image",
        "Submit once, only at zero credits. Use status after a lost reply.",
        "",
        "project id prompt",
    ),
    tool(
        "video",
        "Submit once within the owner's video budget.",
        "",
        "project id prompt max_credits",
    ),
    tool("status", "Read a saved local job report.", "id", "id"),
    tool(
        "upload",
        "Upload a local image to the selected project.",
        "project id path",
        "project id path",
    ),
    tool("library", "List locally recorded media IDs.", "project", ""),
    tool(
        "download",
        "Retrieve media by project and ID. Supply mode and aspect for uncatalogued IDs.",
        "project media_id mode aspect out",
        "project media_id",
    ),
    tool(
        "recover",
        "Retrieve known results without resubmitting a job.",
        "project id out",
        "project id",
    ),
    tool(
        "upscale",
        "Plan, inspect available exports or run a single size. Run requires id and resolution.",
        "action mode project media_id id resolution max_credits out allow_unpriced",
        "action mode project media_id",
    ),
    tool(
        "batch",
        "Plan jobs with a total credit cap. Use start for background work. Run blocks this connection. Status and cancel take only id.",
        "action id max_credits jobs",
        "action id",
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
        "max_credits" | "duration" | "count" => json!({"type":"integer","minimum":0}),
        "allow_unpriced" => {
            json!({"type":"boolean","description":"Only with owner approval for an included export lacking a quote. Never for 4K video."})
        }
        "live" | "references" => json!({"type":"boolean"}),
        "refs" | "frames" | "characters" | "layers" => {
            json!({"type":"array","items":{"type":"string"}})
        }
        "ref_ids" | "frame_ids" => {
            json!({"type":"array","items":{"type":"string","format":"uuid"}})
        }
        "jobs" => {
            json!({"type":"array","minItems":1,"items":object("row","mode","id project mode prompt")})
        }
        "action" => json!({"type":"string","enum":match name {
            "upscale"=> &["plan","options","run"][..],
            "clip"=> &["edit","extend"],
            "design"=> &["svg","layers"],
            "batch"=> &["plan","run","start","status","cancel"],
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
    shape["properties"] = props;
    shape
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
        "status" => argv.push(take(args, "id")?),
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
            if name == "batch" && matches!(argv[1].as_str(), "status" | "cancel") {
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
            json!({"isError":r.is_err(),"content":[{"type":"text","text":response(r).to_string()}]})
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
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        match serde_json::from_str(&line) {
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
