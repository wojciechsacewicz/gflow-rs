use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};
use uuid::Uuid;

fn invoke(action: &str, phase: &str, input: &Value, success: bool) -> Value {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_gflow-rs"))
        .args(["clip", action, phase])
        .env("HOME", &dir)
        .env_remove("GFLOW_RS_VIDEO_BUDGET")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{input}").unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.success(),
        success,
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(!dir.join(".local/share/gflow-rs/worker.sock").exists());
    std::fs::remove_dir_all(dir).unwrap();
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(!result.to_string().contains("PRIVATE_PROMPT"));
    result
}

#[test]
fn clip_jobs_validate_source_and_duration_before_launch() {
    let input = json!({"project":Uuid::new_v4(),"media_id":Uuid::new_v4(),"id":Uuid::new_v4(),"prompt":"PRIVATE_PROMPT"});
    for action in ["edit", "extend"] {
        let v = invoke(action, "plan", &input, true);
        assert_eq!(v["media_id"], input["media_id"]);
        assert_eq!(v["submitted"], false);
        assert_eq!(v["validated"], false);
        assert_eq!(v["next"], "set_max_credits");
        assert_eq!(
            v["duration"],
            if action == "extend" {
                json!(4)
            } else {
                Value::Null
            }
        );
        let v = invoke(action, "run", &input, false);
        assert_eq!(v["code"], "credit_guard");
        assert_eq!(v["retry"], false);
    }
    for (field, val) in [
        ("duration", json!(2)),
        ("duration", json!(11)),
        ("project", input["media_id"].clone()),
        ("media_id", json!(Uuid::nil())),
        ("refs", json!(["unknown.png"])),
        ("prompt", json!(" ")),
    ] {
        let mut invalid = input.clone();
        invalid[field] = val;
        invoke("extend", "plan", &invalid, false);
    }
    let mut seconds = input.clone();
    seconds["duration"] = json!(10);
    assert_eq!(invoke("extend", "plan", &seconds, true)["duration"], 10);
    invoke("edit", "plan", &seconds, false);
}
