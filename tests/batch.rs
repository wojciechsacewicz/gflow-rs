use serde_json::{Value, json};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use std::{fs, path::PathBuf};
use uuid::Uuid;

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        let home = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir(&home).unwrap();
        let test = Self(home);
        fs::create_dir_all(test.root()).unwrap();
        #[cfg(unix)]
        fs::set_permissions(test.root(), fs::Permissions::from_mode(0o700)).unwrap();
        fs::create_dir(test.root().join("daemon.lock")).unwrap();
        test
    }

    fn call(&self, args: &[&str], manifest: Option<&Value>, ok: bool) -> Value {
        self.cli(&[&["batch"][..], args].concat(), manifest, ok)
    }

    fn spawn(&self, args: &[&str], manifest: Option<&Value>) -> std::process::Child {
        let mut child = Command::new(env!("CARGO_BIN_EXE_gflow-rs"))
            .args(args)
            .env("HOME", &self.0)
            .env_remove("GFLOW_RS_VIDEO_BUDGET")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        if let Some(data) = manifest {
            write!(child.stdin.take().unwrap(), "{data}").unwrap();
        }
        child
    }

    fn cli(&self, args: &[&str], manifest: Option<&Value>, ok: bool) -> Value {
        let output = self.spawn(args, manifest).wait_with_output().unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(output.status.success(), ok, "{reply}");
        assert!(!reply.to_string().contains("PRIVATE_BATCH_PROMPT"));
        reply
    }

    fn mcp(&self, action: &str, mut args: Value) -> Value {
        args["action"] = json!(action);
        let message = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"batch","arguments":args}});
        let reply = self.cli(&["mcp"], Some(&message), true);
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    fn root(&self) -> PathBuf {
        self.0.join(".local/share/gflow-rs")
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn manifest() -> Value {
    let image = |id| json!({"mode":"image","project":Uuid::new_v4(),"id":id,"prompt":"PRIVATE_BATCH_PROMPT"});
    json!({"id":Uuid::new_v4(),"max_credits":0,"jobs":[image(Uuid::new_v4()),image(Uuid::new_v4())]})
}

#[test]
fn validate_every_row_and_sum_credit_caps_before_opening_a_worker() {
    let test = Sandbox::new();
    let mut batch = manifest();
    for row in batch["jobs"].as_array_mut().unwrap() {
        row["mode"] = json!("video");
        row["max_credits"] = json!(4);
    }
    batch["max_credits"] = json!(8);
    let planned = test.call(&["plan"], Some(&batch), true);
    assert_eq!(planned["reserved_credits"], 8);
    assert_eq!(planned["submitted"], false);
    assert_eq!(test.mcp("plan", batch.clone()), planned);
    batch["max_credits"] = json!(7);
    assert_eq!(
        test.call(&["plan"], Some(&batch), false)["code"],
        "credit_guard"
    );
    batch["max_credits"] = json!(u32::MAX);
    batch["jobs"][0]["max_credits"] = json!(u32::MAX);
    assert_eq!(
        test.call(&["plan"], Some(&batch), false)["code"],
        "credit_guard"
    );
    let mut invalid = manifest();
    invalid["jobs"][1]["id"] = invalid["jobs"][0]["id"].clone();
    assert!(
        test.call(&["plan"], Some(&invalid), false)["detail"]
            .as_str()
            .unwrap()
            .contains("duplicate")
    );
    let mut invalid = manifest();
    invalid["jobs"][1]["count"] = json!(5);
    assert!(
        test.call(&["start"], Some(&invalid), false)["detail"]
            .as_str()
            .unwrap()
            .contains("count")
    );
    assert!(!test.root().join("queue").exists());
}

#[test]
fn legacy_paused_batch_is_ready_can_be_cancelled_and_rejects_manifest_drift() {
    let test = Sandbox::new();
    fs::write(test.root().join("paused"), "owner required").unwrap();
    let mut batch = manifest();
    let id = batch["id"].as_str().unwrap().to_string();
    let blocked = test.call(&["run"], Some(&batch), false);
    assert_eq!(blocked["state"], "blocked");
    let checkpoint = test
        .root()
        .join("batches")
        .join(&id)
        .join("checkpoint.json");
    fs::write(checkpoint, r#"[0,"paused"]"#).unwrap();
    let status = test.call(&["status", &id], None, true);
    assert_eq!(status["state"], "ready");
    assert_eq!(status["completed"], 0);
    assert_eq!(test.mcp("status", json!({"id":id})), status);
    assert_eq!(test.mcp("cancel", json!({"id":id}))["state"], "cancelled");
    assert_eq!(
        test.call(&["status", &id], None, true)["state"],
        "cancelled"
    );
    assert_eq!(
        test.call(&["run"], Some(&batch), true)["state"],
        "cancelled"
    );
    batch["jobs"][1]["prompt"] = json!("different");
    assert!(
        test.call(&["run"], Some(&batch), false)["detail"]
            .as_str()
            .unwrap()
            .contains("manifest")
    );
    assert!(test.root().join("paused").exists());
    for path in fs::read_dir(test.root().join("batches").join(id)).unwrap() {
        let text = fs::read_to_string(path.unwrap().path()).unwrap();
        assert!(!text.contains("PRIVATE_BATCH_PROMPT"));
    }
}

#[test]
fn cancel_a_background_row_waiting_on_the_worker_queue() {
    let test = Sandbox::new();
    let gate = fs::File::create(test.root().join("queue")).unwrap();
    gate.lock().unwrap();
    let batch = manifest();
    let id = batch["id"].as_str().unwrap();
    let start = test.call(&["start"], Some(&batch), true);
    assert_eq!(start["state"], "ready");
    let wait = |check: fn(&Value) -> bool| {
        let start = std::time::Instant::now();
        loop {
            let status = test.call(&["status", id], None, true);
            if check(&status) {
                return status;
            }
            assert!(
                start.elapsed() < std::time::Duration::from_secs(5),
                "{status}"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    wait(|s| s["state"] == "dispatching" && s["runner_active"] == true);
    let collision = test.call(&["run"], Some(&batch), false);
    assert!(
        collision["detail"]
            .as_str()
            .unwrap()
            .contains("already running")
    );
    let mut competing = batch.clone();
    competing["id"] = json!(Uuid::new_v4());
    let refused = test.call(&["start"], Some(&competing), false);
    assert!(refused["detail"].as_str().unwrap().contains("reserved"));
    let cancel = test.call(&["cancel", id], None, true);
    assert_eq!(cancel["state"], "cancelled");
    assert_eq!(cancel["jobs"][1]["state"], "cancelled");
    drop(gate);
    let status = wait(|s| s["runner_active"] == false);
    assert_eq!(status["completed"], 0);
    assert_eq!(status["state"], "cancelled");
    assert!(!test.root().join("worker.sock").exists());
    assert_eq!(
        test.call(&["start"], Some(&batch), true)["state"],
        "cancelled"
    );
}

#[test]
fn fail_closed_when_a_claimed_row_has_no_receipt() {
    let test = Sandbox::new();
    let batch = manifest();
    let report = test.call(&["run"], Some(&batch), false);
    assert_eq!(report["state"], "blocked");
    assert_eq!(report["jobs"][0]["state"], "blocked");
    assert_eq!(report["jobs"][1]["state"], "queued");
    fs::remove_file(test.root().join("queue")).unwrap();
    let mut standalone = batch["jobs"][0].clone();
    standalone.as_object_mut().unwrap().remove("mode");
    let conflict = test.cli(&["image"], Some(&standalone), false);
    assert!(
        conflict["detail"].as_str().unwrap().contains("reserved"),
        "{conflict}"
    );
    let row_id = batch["jobs"][0]["id"].as_str().unwrap();
    let row_dir = test.root().join(row_id);
    fs::create_dir(&row_dir).unwrap();
    fs::write(
        row_dir.join("status.json"),
        json!({"state":"complete","id":row_id}).to_string(),
    )
    .unwrap();
    let retry = test.call(&["start"], Some(&batch), false);
    assert_eq!(retry["state"], "blocked");
    assert_eq!(retry["retry"], false);
    assert!(!test.root().join("queue").exists());
}

#[test]
fn interrupted_dispatch_cannot_adopt_an_unrelated_receipt() {
    let test = Sandbox::new();
    let gate = fs::File::create(test.root().join("queue")).unwrap();
    gate.lock().unwrap();
    let batch = manifest();
    let id = batch["id"].as_str().unwrap();
    let row_id = batch["jobs"][0]["id"].as_str().unwrap();
    let mut runner = test.spawn(&["batch", "run"], Some(&batch));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        let reply = test
            .spawn(&["batch", "status", id], None)
            .wait_with_output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&reply.stdout).unwrap();
        if reply["state"] == "dispatching" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    runner.kill().unwrap();
    runner.wait().unwrap();
    drop(gate);
    assert_eq!(
        test.call(&["status", id], None, true)["state"],
        "dispatching"
    );
    let row_dir = test.root().join(row_id);
    fs::create_dir(&row_dir).unwrap();
    fs::write(
        row_dir.join("status.json"),
        json!({"state":"complete","id":row_id}).to_string(),
    )
    .unwrap();
    let retry = test.call(&["run"], Some(&batch), false);
    assert_eq!(retry["state"], "blocked");
    assert_eq!(retry["completed"], 0);
}

#[test]
fn single_background_prompt_returns_ids_and_preserves_cancellation() {
    let test = Sandbox::new();
    let gate = fs::File::create(test.root().join("queue")).unwrap();
    gate.lock().unwrap();
    let reply = test.cli(&["image", "--no-wait", "PRIVATE_BATCH_PROMPT"], None, true);
    let id = reply["batch_id"].as_str().unwrap();
    let status = test.call(&["status", id], None, true);
    assert_eq!(status["jobs"][0]["id"], reply["id"]);
    assert_eq!(status["max_credits"], 0);
    assert_eq!(test.call(&["cancel", id], None, true)["state"], "cancelled");
    drop(gate);
    let start = std::time::Instant::now();
    while test.call(&["status", id], None, true)["runner_active"] == true {
        assert!(start.elapsed() < std::time::Duration::from_secs(8));
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    assert!(!test.root().join("worker.sock").exists());
}

#[test]
fn batch_defaults_are_stable_for_the_same_manifest() {
    let test = Sandbox::new();
    let manifest = json!({"id":Uuid::new_v4(),"jobs":[{"mode":"image","prompt":"one"},{"mode":"image","prompt":"two"}]});
    let plan = test.call(&["plan"], Some(&manifest), true);
    assert_ne!(plan["jobs"][0]["id"], plan["jobs"][1]["id"]);
    assert_eq!(plan, test.call(&["plan"], Some(&manifest), true));
    assert!(!test.root().join("queue").exists());
}
