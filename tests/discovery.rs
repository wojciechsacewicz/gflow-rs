use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};
use uuid::Uuid;

#[test]
fn discovery_rejects_bad_requests_before_starting_a_worker() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let root = dir.join(".local/share/gflow-rs");
    let existing = Uuid::new_v4();
    std::fs::create_dir_all(root.join(existing.to_string())).unwrap();
    let project = Uuid::new_v4().to_string();
    for (args, payload, error) in [
        (
            vec!["doctor", "live", "--deep", "invalid"],
            json!({}),
            "invalid project",
        ),
        (
            vec!["options", "image", &project],
            json!({"model":""}),
            "invalid model",
        ),
        (
            vec!["options", "image", &project],
            json!({"references":true}),
            "video",
        ),
        (
            vec!["options", "video", &project],
            json!({"prompt":"private"}),
            "invalid options",
        ),
        (
            vec!["project", "create"],
            json!({"id":existing,"name":"private"}),
            "duplicate",
        ),
        (
            vec!["project", "create"],
            json!({"id":Uuid::new_v4(),"name":"  "}),
            "invalid project name",
        ),
    ] {
        let mut p = Command::new(env!("CARGO_BIN_EXE_gflow-rs"))
            .args(args)
            .env("HOME", &dir)
            .env_remove("GFLOW_RS_BROWSER")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(p.stdin.take().unwrap(), "{payload}").unwrap();
        let reply = p.wait_with_output().unwrap();
        let value: Value = serde_json::from_slice(&reply.stdout).unwrap();
        assert!(!reply.status.success());
        assert!(value["detail"].as_str().unwrap().contains(error), "{value}");
        assert_eq!(value["retry"], false);
        assert!(!value.to_string().contains("private"));
        assert!(!root.join("queue").exists());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn fresh_profile_guides_the_owner_without_opening_chrome() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let exe = env!("CARGO_BIN_EXE_gflow-rs");
    let check = |command: &str| {
        let result = Command::new(exe)
            .env("HOME", &dir)
            .env("GFLOW_RS_CHROME", exe)
            .env("GFLOW_RS_BROWSER", "headless")
            .arg(command)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let root = dir.join(".local/share/gflow-rs");
    let local = check("doctor");
    assert_eq!(local["next"], "login");
    assert_eq!(local["command"], "gflow-rs login");
    assert_eq!(local["session_checked"], false);
    assert!(!root.join("profile").exists());
    std::fs::write(root.join("paused"), "review").unwrap();
    let paused = check("doctor");
    assert_eq!(paused["next"], "owner_review");
    assert!(paused.get("command").is_none());
    std::fs::remove_dir_all(dir).unwrap();
}
