use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

fn run(args: &[&str], input: Value, ok: bool) -> Value {
    let mut p = Command::new(env!("CARGO_BIN_EXE_gflow-rs"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    if !input.is_null() {
        writeln!(p.stdin.take().unwrap(), "{input}").unwrap();
    }
    let out = p.wait_with_output().unwrap();
    assert_eq!(out.status.success(), ok, "{:?}", out);
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(!v.to_string().contains("PRIVATE_PROMPT"));
    v
}
#[test]
fn validate_real_requests() {
    let caps = run(&["capabilities"], json!(null), true);
    let ratios = caps["image"]["aspects"].as_array().unwrap();
    assert_eq!(ratios.len(), 14);
    let mut job = json!({"project":uuid::Uuid::new_v4(),"prompt":"PRIVATE_PROMPT","resolution":"2K","thinking":"high","count":4});
    for ratio in ratios {
        job["aspect"] = ratio.clone();
        assert_eq!(run(&["plan", "image"], job.clone(), true)["aspect"], *ratio);
    }
    for (key, bad) in [
        ("count", json!(5)),
        ("resolution", json!("4K")),
        ("asking", json!(true)),
        ("project", json!("../")),
        ("thinking", json!("auto")),
        ("refs", json!(["/no/such/image"])),
    ] {
        let mut invalid = job.clone();
        invalid[key] = bad;
        run(&["plan", "image"], invalid, false);
    }
}
#[test]
fn video_never_spends_by_default() {
    let job = json!({"project":uuid::Uuid::new_v4(),"prompt":"PRIVATE_PROMPT"});
    assert_eq!(
        run(&["plan", "video"], job.clone(), true)["model"],
        "Omni 1.2 Flash"
    );
    assert_eq!(run(&["video"], job, false)["code"], "credit_guard");
}
#[test]
fn mcp_cli_share_contract() {
    let mut p = Command::new(env!("CARGO_BIN_EXE_gflow-rs"))
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = p.stdin.take().unwrap();
    let job = json!({"project":uuid::Uuid::new_v4(),"prompt":"PRIVATE_PROMPT","model":"Studio model (preview)","resolution":"720p","duration":15,"count":2});
    let mut args = job.clone();
    args["mode"] = json!("video");
    for (method, params) in [
        ("initialize", json!({})),
        ("tools/list", json!({})),
        ("tools/call", json!({"name":"plan","arguments":args})),
        ("tools/call", json!({"name":"video","arguments":job})),
        (
            "tools/call",
            json!({"name":"doctor","arguments":{"project":job["project"]}}),
        ),
    ] {
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","id":1,"method":method,"params":params})
        )
        .unwrap();
    }
    drop(stdin);
    let output = String::from_utf8(p.wait_with_output().unwrap().stdout).unwrap();
    assert!(!output.contains("PRIVATE_PROMPT"));
    let v: Vec<Value> = output
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(v[0]["result"]["serverInfo"]["name"], "gflow-rs");
    assert!(
        v[1]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "video"
                && t["inputSchema"]["properties"]["max_credits"]["type"] == "integer")
    );
    let plan = run(&["plan", "video"], job, true);
    assert_eq!(plan["model"], "Studio model (preview)");
    assert_eq!(
        serde_json::from_str::<Value>(v[2]["result"]["content"][0]["text"].as_str().unwrap())
            .unwrap(),
        plan
    );
    assert_eq!(v[3]["result"]["isError"], true);
    assert!(
        v[4]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("project requires live=true")
    );
}
#[test]
fn real_reference_and_video_bounds() {
    let file = std::env::temp_dir().join(format!("{}.png", uuid::Uuid::new_v4()));
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=blue:s=64x64",
                "-frames:v",
                "1",
                "-threads",
                "1"
            ])
            .arg(&file)
            .status()
            .unwrap()
            .success()
    );
    let mut job =
        json!({"project":uuid::Uuid::new_v4(),"prompt":"PRIVATE_PROMPT","refs":vec![&file;14]});
    assert_eq!(run(&["plan", "image"], job.clone(), true)["refs"], 14);
    run(&["plan", "video"], job.clone(), false);
    job["refs"] = json!([]);
    job["frames"] = json!([file, file]);
    job["duration"] = json!(11);
    run(&["plan", "video"], job.clone(), false);
    job["duration"] = json!(10);
    run(&["plan", "video"], job, true);
    std::fs::remove_file(file).unwrap();
}
#[test]
#[ignore = "uses the real Flow website with an empty profile"]
fn signed_out_stops() {
    let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let output = Command::new(env!("CARGO_BIN_EXE_gflow-rs"))
        .arg("projects")
        .env("HOME", &home)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let details: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        matches!(details["detail"].as_str(), Some("owner login required")),
        "{details}"
    );
    Command::new(env!("CARGO_BIN_EXE_gflow-rs"))
        .arg("stop")
        .env("HOME", &home)
        .output()
        .unwrap();
    std::fs::remove_dir_all(home).unwrap();
}
#[test]
fn no_implicit_login_or_upload() {
    run(&["login"], Value::Null, false);
    let job = json!({"project":uuid::Uuid::new_v4(),"prompt":"PRIVATE_PROMPT","resolution":"2k","thinking":"High"});
    let plan = run(&["plan", "image"], job.clone(), true);
    assert_eq!(plan["thinking"], "high");
    assert_eq!(plan["resolution"], "2K");
    assert_eq!(
        run(&["image"], job, false)["detail"],
        "submission requires a unique id UUID"
    );
}
#[test]
#[ignore = "reads the signed-in project and adjusts settings without submitting"]
fn live_project_settings() {
    let project = std::env::var("GFLOW_RS_TEST_PROJECT").expect("set GFLOW_RS_TEST_PROJECT");
    for (kind, model, extra) in [
        (
            "image",
            "Nano Banana 3",
            json!({"resolution":"2K","thinking":"high","aspect":"1:1"}),
        ),
        (
            "video",
            "Omni 1.2 Flash",
            json!({"resolution":"360p","duration":4,"aspect":"16:9"}),
        ),
    ] {
        let offered = run(&["models", kind, &project], Value::Null, true);
        assert!(
            offered["models"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.as_str().unwrap().contains(model))
        );
        let mut job = extra;
        job["project"] = json!(project);
        job["prompt"] = json!("PRIVATE_PROMPT");
        let result = run(&["check", kind], job, true);
        assert_eq!(result["settings_checked"], true);
        assert_eq!(result["submitted"], false);
    }
}

#[test]
#[ignore = "opens a real signed-in Flow project"]
fn sequential_processes_use_the_same_profile_and_stop() {
    let project = std::env::var("GFLOW_RS_TEST_PROJECT").unwrap();
    let first = run(&["models", "image", &project], Value::Null, true);
    let next = run(&["models", "image", &project], Value::Null, true);
    assert_eq!(first["models"], next["models"]);
    assert_eq!(first["warm"], false);
    assert_eq!(next["warm"], false);
    assert_eq!(run(&["stop"], Value::Null, true)["stopped"], true);
    assert_eq!(run(&["stop"], Value::Null, true)["stopped"], false);
}

#[test]
#[ignore = "requires a real local Flow refusal"]
fn actual_pause_blocks_submission() {
    let info = run(&["capabilities"], Value::Null, true);
    assert_eq!(info["generation_paused"], true);
    let id = std::env::var("GFLOW_RS_REFUSED_JOB").unwrap();
    assert!(
        run(&["status", &id], Value::Null, true)["detail"]
            .as_str()
            .unwrap()
            .contains("PUBLIC_ERROR_UNUSUAL_ACTIVITY")
    );
    let job = json!({"id":id,"project":std::env::var("GFLOW_RS_TEST_PROJECT").unwrap(),"prompt":"PRIVATE_PROMPT"});
    let err = run(&["image"], job, false);
    assert_eq!(err["code"], "generation_paused");
    assert_eq!(err["retry"], false);
    run(&["resume"], Value::Null, false);
}

#[test]
fn browser_mode_is_explicit_and_validated_offline() {
    for mode in [None, Some("headless"), Some("headed"), Some("typo")] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_gflow-rs"));
        cmd.arg("capabilities").env_remove("GFLOW_RS_BROWSER");
        if let Some(value) = mode {
            cmd.env("GFLOW_RS_BROWSER", value);
        }
        let out = cmd.output().unwrap();
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        if mode == Some("typo") {
            assert!(!out.status.success());
            assert_eq!(data["retry"], false);
        } else {
            assert!(out.status.success());
            let default = if cfg!(target_os = "linux") {
                "headed"
            } else {
                "headless"
            };
            assert_eq!(data["browser_mode"], mode.unwrap_or(default));
            assert_eq!(data["browser_reuse"], false);
            assert_eq!(data["headless"], mode.unwrap_or(default) == "headless");
        }
    }
}

#[test]
fn cli_and_mcp_report_pause_and_diagnostics_without_opening_a_worker() {
    let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let root = home.join(".local/share/gflow-rs");
    let id = uuid::Uuid::new_v4().to_string();
    std::fs::create_dir_all(root.join(&id)).unwrap();
    std::fs::write(root.join("paused"), "owner review").unwrap();
    let state = json!({"state":"submission_uncertain","retry":false,"diagnostics":{"phase":"result","response":{"operation":"image_status","http_status":200,"refused":false}}});
    std::fs::write(root.join(&id).join("status.json"), state.to_string()).unwrap();
    for mode in ["headed", "headless"] {
        let tool = || {
            let mut c = Command::new(env!("CARGO_BIN_EXE_gflow-rs"));
            c.env("HOME", &home).env("GFLOW_RS_BROWSER", mode);
            c
        };
        let cli = tool().args(["status", &id]).output().unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&cli.stdout).unwrap(), state);
        let mut mcp = tool()
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = mcp.stdin.take().unwrap();
        for (name, args) in [
            ("capabilities", json!({})),
            ("status", json!({"id":id})),
            (
                "image",
                json!({"id":uuid::Uuid::new_v4(),"project":uuid::Uuid::new_v4(),"prompt":"PRIVATE_PROMPT"}),
            ),
        ] {
            writeln!(input,"{}",json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}})).unwrap();
        }
        drop(input);
        let output = String::from_utf8(mcp.wait_with_output().unwrap().stdout).unwrap();
        let results: Vec<Value> = output
            .lines()
            .map(|line| {
                let msg: Value = serde_json::from_str(line).unwrap();
                serde_json::from_str(msg["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
            })
            .collect();
        assert_eq!(results[0]["browser_mode"], mode);
        assert_eq!(results[0]["generation_paused"], true);
        assert_eq!(results[1], state);
        assert_eq!(results[2]["code"], "generation_paused");
        assert_eq!(results[2]["retry"], false);
        assert!(!output.contains("PRIVATE_PROMPT"));
        assert!(!root.join("queue").exists());
    }
    std::fs::remove_dir_all(home).unwrap();
}
