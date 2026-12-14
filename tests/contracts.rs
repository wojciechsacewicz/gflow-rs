use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};
use uuid::Uuid;

fn request(home: &std::path::Path, args: &[&str], data: &Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_gflow-rs"))
        .args(args)
        .env("HOME", home)
        .env_remove("GFLOW_RS_VIDEO_BUDGET")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{data}").unwrap();
    let out = child.wait_with_output().unwrap();
    let value: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.success(), value.get("code").is_none(), "{value}");
    value
}
#[test]
fn validate_bindings_without_a_worker() {
    let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let state = root.join(".local/share/gflow-rs");
    std::fs::create_dir_all(&state).unwrap();
    let id = Uuid::new_v4();
    let project = Uuid::new_v4();
    let reference = Uuid::new_v4();
    let mut job = json!({"id":id,"project":project,"prompt":"violet","ref_ids":[reference],"characters":["Sample"]});
    let plan = request(&root, &["plan", "image"], &job);
    assert_eq!(plan["refs"], 2, "{plan}");
    assert_eq!(plan["submitted"], false);
    job["frame_ids"] = json!([reference]);
    assert_eq!(
        request(&root, &["plan", "video"], &job)["code"],
        "invalid_request"
    );
    job.as_object_mut().unwrap().remove("ref_ids");
    job.as_object_mut().unwrap().remove("characters");
    assert_eq!(request(&root, &["plan", "video"], &job)["frames"], 1);
    assert_eq!(
        request(&root, &["plan", "image"], &job)["code"],
        "invalid_request"
    );
    assert!(!state.join("worker.sock").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn mcp_routes_only_public_actions_and_returns_the_cli_plan() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let job = json!({"mode":"image","project":Uuid::new_v4(),"media_id":Uuid::new_v4(),"resolution":"8K"});
    let mut child = Command::new(env!("CARGO_BIN_EXE_gflow-rs"))
        .arg("mcp")
        .env("HOME", &dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut plan = job.clone();
    plan["action"] = json!("plan");
    for (name, data) in [
        ("upscale", plan),
        ("batch", json!({"action":"__batch","id":Uuid::new_v4()})),
        ("resume", json!({})),
        ("clip", json!({"action":"edit"})),
    ] {
        writeln!(input,"{}",json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":data}})).unwrap();
    }
    drop(input);
    let replies: Vec<Value> = String::from_utf8(child.wait_with_output().unwrap().stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(replies.len(), 4);
    let result: Value =
        serde_json::from_str(replies[0]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(result, request(&dir, &["upscale", "plan"], &job));
    for r in &replies[1..] {
        assert!(
            r["result"]["isError"] == true || r["error"]["code"] == -32602,
            "{r}"
        );
    }
    assert!(!dir.join(".local/share/gflow-rs/worker.sock").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn discovery_exposes_the_public_job_contract_only() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_gflow-rs"))
        .arg("mcp")
        .env("HOME", &dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(
        child.stdin.take().unwrap(),
        "{}",
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})
    )
    .unwrap();
    let reply: Value = serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap();
    let tools: std::collections::BTreeMap<_, _> = reply["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["name"].as_str().unwrap(), &t["inputSchema"]))
        .collect();
    let public = [
        "capabilities",
        "doctor",
        "credits",
        "projects",
        "project_create",
        "models",
        "options",
        "plan",
        "check",
        "image",
        "video",
        "status",
        "upload",
        "library",
        "download",
        "recover",
        "upscale",
        "batch",
        "clip",
        "design",
    ];
    assert_eq!(tools.len(), public.len());
    for name in public {
        assert_eq!(tools[name]["additionalProperties"], false, "{name}");
    }
    let job = &tools["plan"]["properties"];
    assert_eq!(&tools["check"]["properties"], job);
    assert_eq!(
        &tools["batch"]["properties"]["jobs"]["items"]["properties"],
        &{
            let mut row = job.clone();
            row.as_object_mut().unwrap().remove("wait");
            row
        }
    );
    assert_eq!(
        tools["upscale"]["properties"]["allow_unpriced"]["type"],
        "boolean"
    );
    let mut submit = job.clone();
    submit.as_object_mut().unwrap().remove("mode");
    assert_eq!(submit["wait"]["type"], "boolean");
    for name in ["image", "video"] {
        assert_eq!(tools[name]["properties"], submit);
    }
    let forged = json!({"project":Uuid::new_v4(),"prompt":"test","batch_id":Uuid::new_v4()});
    assert_eq!(
        request(&dir, &["plan", "image"], &forged)["code"],
        "invalid_request"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn automatic_projects_reuse_history_without_creating_on_uncertainty() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let root = dir.join(".local/share/gflow-rs");
    let plan = || {
        request(
            &dir,
            &["plan", "image"],
            &json!({"prompt":"test","model":"nano3","out":dir.join("new/dir/image.png")}),
        )
    };
    let initial = plan();
    assert_eq!(initial["model"], "Nano Banana 3");
    assert!(initial["project"].is_null());
    assert!(!dir.join("new").exists());
    let id = Uuid::new_v4();
    let project = Uuid::new_v4();
    let job = root.join(id.to_string());
    std::fs::create_dir_all(&job).unwrap();
    std::fs::write(
        job.join("status.json"),
        json!({"state":"complete","project":project,"id":id}).to_string(),
    )
    .unwrap();
    assert_eq!(plan()["project"], json!(project));
    let state = root.join("last-project");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("status.json"),
        json!({"creating":Uuid::new_v4()}).to_string(),
    )
    .unwrap();
    let reply = request(&dir, &["image"], &json!({"prompt":"x","id":id}));
    assert!(reply["detail"].as_str().unwrap().contains("duplicate job"));
    assert!(
        plan()["detail"]
            .as_str()
            .unwrap()
            .contains("creation uncertain")
    );
    let pin = Uuid::new_v4();
    let explicit = request(
        &dir,
        &["plan", "image"],
        &json!({"prompt":"test","project":pin}),
    );
    assert_eq!(explicit["project"], json!(pin));
    assert!(!root.join("queue").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn video_budget_can_come_from_either_source_but_cannot_exceed_a_ceiling() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let job = json!({"prompt":"test","model":"omni","max_credits":7});
    let plan = request(&dir, &["plan", "video"], &job);
    assert_eq!(plan["model"], "Omni 1.2 Flash");
    assert_eq!(plan["max_credits"], 7);
    for cap in [0, 5, 8] {
        let run = |args: &[&str]| {
            Command::new(env!("CARGO_BIN_EXE_gflow-rs"))
                .env("HOME", &dir)
                .env("GFLOW_RS_VIDEO_BUDGET", cap.to_string())
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap()
        };
        let reply = run(&["plan", "video", "Dawn"]).wait_with_output().unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&reply.stdout).unwrap()["max_credits"],
            cap
        );
        let mut child = run(&["plan", "video"]);
        writeln!(child.stdin.take().unwrap(), "{job}").unwrap();
        let reply = child.wait_with_output().unwrap();
        assert_eq!(reply.status.success(), cap >= 7);
    }
    assert!(!dir.join(".local/share/gflow-rs/queue").exists());
    std::fs::remove_dir_all(dir).unwrap();
}
