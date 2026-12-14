use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};
use uuid::Uuid;

#[test]
fn export_requests_validate_without_a_browser() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let root = dir.join(".local/share/gflow-rs");
    fs::create_dir_all(&root).unwrap();
    let invoke = |op: &str, job: &Value, pass: bool| {
        let mut p = Command::new(env!("CARGO_BIN_EXE_gflow-rs"))
            .args(["upscale", op])
            .env("HOME", &dir)
            .env_remove("GFLOW_RS_VIDEO_BUDGET")
            .env("GFLOW_RS_BROWSER", "headed")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(p.stdin.take().unwrap(), "{job}").unwrap();
        let reply = p.wait_with_output().unwrap();
        let v: Value = serde_json::from_slice(&reply.stdout).unwrap();
        assert_eq!(reply.status.success(), pass, "{v}");
        assert!(!root.join("worker.sock").exists());
        v
    };
    let mut job = json!({"project":Uuid::new_v4(),"media_id":Uuid::new_v4(),"id":Uuid::new_v4()});
    for (mode, size, want) in [
        ("image", "2k", Some("2K")),
        ("image", "4K", Some("4K")),
        ("image", "8K", Some("8K")),
        ("video", "1080p", Some("1080p")),
        ("video", "720p", Some("720p")),
        ("video", "4k", Some("4K")),
        ("image", "1080p", None),
        ("video", "8K", None),
        ("image", "12K", None),
    ] {
        job["mode"] = json!(mode);
        job["resolution"] = json!(size);
        let v = invoke("plan", &job, want.is_some());
        if let Some(size) = want {
            assert_eq!(v["resolution"], size);
            if mode == "video" && size == "4K" {
                assert_eq!(v["next"], "set_max_credits");
                assert_eq!(v["validated"], false);
            }
            assert_eq!(v["submitted"], false);
        }
    }
    job["resolution"] = json!("8K");
    fs::write(dir.join("existing.png"), "keep").unwrap();
    job["out"] = json!(dir.join("existing.jpg"));
    invoke("plan", &job, false);
    job["out"] = json!(dir.join("wrong.mp4"));
    invoke("run", &job, false);
    job["out"] = Value::Null;
    let cli_plan = invoke("plan", &job, true);
    let mut mcp = Command::new(env!("CARGO_BIN_EXE_gflow-rs"))
        .arg("mcp")
        .env("HOME", &dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut args = job.clone();
    args["action"] = json!("plan");
    writeln!(mcp.stdin.take().unwrap(),"{}",json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"upscale","arguments":args}})).unwrap();
    let v: Value = serde_json::from_slice(&mcp.wait_with_output().unwrap().stdout).unwrap();
    assert_eq!(v["result"]["isError"], false);
    assert_eq!(
        serde_json::from_str::<Value>(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap(),
        cli_plan
    );
    let mut incomplete = job.clone();
    incomplete.as_object_mut().unwrap().remove("resolution");
    invoke("plan", &incomplete, false);
    let used = root.join(Uuid::new_v4().to_string());
    fs::create_dir(&used).unwrap();
    let mut reused = job.clone();
    reused["id"] = json!(used.file_name().unwrap().to_str().unwrap());
    invoke("plan", &reused, false);
    job["mode"] = json!("video");
    job["resolution"] = json!("4K");
    job["max_credits"] = json!(0);
    assert_eq!(invoke("run", &job, false)["code"], "credit_guard");
    fs::remove_dir_all(dir).unwrap();
}
