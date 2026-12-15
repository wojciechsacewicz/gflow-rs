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
    for (a, b) in [("a.png", "a.jpg/b.png"), ("a.png/b.png", "a.png")] {
        let input = json!({"jobs":[{"mode":"image","prompt":"x","out_file":a},{"mode":"image","prompt":"x","out_file":b}]});
        test.call(&["plan"], Some(&input), false);
    }
    #[cfg(target_os="macos")]
    test.call(&["plan"],Some(&json!({"jobs":[{"mode":"image","prompt":"x","out_file":"é.png"},{"mode":"image","prompt":"x","out_file":"e\u{301}.png"}]})),false);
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
    let saved = fs::read(&checkpoint).unwrap();
    assert!(serde_json::from_slice::<(usize, String)>(&saved).is_err());
    fs::write(checkpoint, r#"[0,"paused"]"#).unwrap();
    let index = test.root().join("batches");
    assert_eq!(test.call(&["status", &id], None, true)["state"], "blocked");
    let row = batch["jobs"][0]["id"].as_str().unwrap();
    fs::remove_file(index.join(format!("{row}.claim"))).unwrap();
    fs::remove_file(index.join(format!("{row}.queued"))).unwrap();
    fs::write(index.join("indexed-v3"), "").unwrap();
    let damaged = index.join(Uuid::new_v4().to_string());
    fs::create_dir(&damaged).unwrap();
    fs::write(damaged.join("queue.json"), "{").unwrap();
    test.cli(&["plan", "image"], Some(&json!({"prompt":"ok"})), true);
    assert_eq!(test.cli(&["status", row], None, true)["batch_id"], id);
    test.cli(
        &["plan", "image"],
        Some(&json!({"id":row,"prompt":"x"})),
        false,
    );
    let status = test.call(&["status", &id], None, true);
    assert_eq!(status["state"], "ready");
    assert_eq!(status["completed"], 0);
    assert_eq!(test.mcp("status", json!({"id":id})), status);
    assert_eq!(test.mcp("cancel", json!({"id":id}))["state"], "cancelled");
    fs::remove_dir_all(damaged).unwrap();
    let other = Uuid::new_v4();
    let sibling = index.join(other.to_string());
    fs::create_dir(&sibling).unwrap();
    let mut legacy: Value =
        serde_json::from_slice(&fs::read(index.join(&id).join("queue.json")).unwrap()).unwrap();
    legacy["id"] = json!(other);
    fs::write(sibling.join("queue.json"), legacy.to_string()).unwrap();
    fs::write(sibling.join("checkpoint.json"), "[0,\"ready\"]").unwrap();
    test.cli(
        &["plan", "image"],
        Some(&json!({"id":Uuid::new_v4(),"prompt":"ok"})),
        true,
    );
    let conflict = test.cli(
        &["plan", "image"],
        Some(&json!({"id":row,"prompt":"x"})),
        false,
    );
    assert!(conflict["detail"].as_str().unwrap().contains("reserved"));
    test.call(&["cancel", &other.to_string()], None, true);
    test.cli(
        &["plan", "image"],
        Some(&json!({"id":row,"prompt":"x"})),
        true,
    );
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
    #[cfg(not(target_os = "linux"))]
    {
        assert_eq!(report["code"], "worker_response_lost");
        assert_eq!(report["retry"], false);
        assert_eq!(report["id"], batch["jobs"][0]["id"]);
        assert_eq!(report["batch_id"], batch["id"]);
    }
    assert_eq!(report["jobs"][0]["state"], "blocked");
    assert_eq!(report["jobs"][1]["state"], "queued");
    let status = test.cli(
        &["status", batch["jobs"][0]["id"].as_str().unwrap()],
        None,
        true,
    );
    assert_eq!(status["state"], "failed_before_submit");
    assert_eq!(status["failure"]["next"], "gflow-rs doctor");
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
    test.call(&["cancel", batch["id"].as_str().unwrap()], None, true);
    for (index, free) in [(0, false), (1, true)] {
        test.cli(
            &["plan", "image"],
            Some(&json!({"id":batch["jobs"][index]["id"],"prompt":"next"})),
            free,
        );
    }
    assert!(!test.root().join("queue").exists());
}

#[test]
fn reconcile_interrupted_rows_from_verified_delivery() {
    for (phase, state, count) in [
        ("submission_uncertain", "submission_uncertain", 1),
        ("delivery_failed", "delivery_failed", 2),
        ("submitting", "refused", 1),
        ("submitting", "preparing", 1),
        ("submission_uncertain", "missing", 1),
        ("delivery_failed", "emergency", 1),
        ("partial", "partial", 2),
    ] {
        let test = Sandbox::new();
        let mut batch = manifest();
        batch["jobs"][0]["count"] = json!(count);
        let id = batch["id"].as_str().unwrap();
        let row = batch["jobs"][0]["id"].as_str().unwrap();
        let project = &batch["jobs"][0]["project"];
        test.call(&["run"], Some(&batch), false);
        let checkpoint = test.root().join("batches").join(id).join("checkpoint.json");
        fs::write(&checkpoint, json!([0, phase]).to_string()).unwrap();
        let dir = test.root().join(row);
        fs::create_dir(&dir).unwrap();
        let media = Uuid::new_v4();
        fs::write(
            dir.join("status.json"),
            json!({"state":state,"id":row,"project":project,"credits":3}).to_string(),
        )
        .unwrap();
        if state == "preparing" || state == "partial" {
            fs::write(
                dir.join("status.json"),
                json!({"state":state,"id":row,"submitted":state=="partial"}).to_string(),
            )
            .unwrap();
            let cancelled = test.call(&["cancel", id], None, true);
            assert_eq!(cancelled["state"], "cancelled");
            assert_eq!(
                cancelled["jobs"][0]["state"],
                if state == "partial" {
                    "partial"
                } else {
                    "cancelled"
                }
            );
            assert_eq!(cancelled["jobs"][1]["state"], "cancelled");
            continue;
        }
        if state == "refused" {
            assert_eq!(test.call(&["status", id], None, true)["state"], "refused");
            assert_eq!(test.call(&["cancel", id], None, true)["state"], "cancelled");
            assert_eq!(test.call(&["status", id], None, true)["state"], "cancelled");
            continue;
        }
        fs::write(dir.join("media.json"),json!({"id":row,"project":project,"mode":"image","aspect":"16:9","count":count,"items":[{"media_id":media}]}).to_string()).unwrap();
        let path = dir.join(format!("{media}.png"));
        image::RgbImage::new(320, 180).save(&path).unwrap();
        if state == "emergency" {
            let backup = checkpoint.parent().unwrap().join(row);
            fs::create_dir(&backup).unwrap();
            fs::write(
                dir.join("status.json"),
                json!({"id":row,"state":"submission_uncertain","project":project}).to_string(),
            )
            .unwrap();
            fs::write(backup.join("status.json"),json!({"id":row,"state":"complete","project":project,"submitted":true,"retry":false,"status_write_failed":true,"files":[{"media_id":media,"path":path,"width":320,"height":180}]}).to_string()).unwrap();
            let status = test.cli(&["status", row], None, false);
            assert_eq!(status["next"], "recover");
            let stalled = test.call(&["status", id], None, false);
            assert_eq!(stalled["completed"], 0);
            assert_eq!(stalled["result"]["files"][0]["media_id"], json!(media));
            test.cli(&["recover"], Some(&json!({"id":row})), true);
            assert_eq!(test.call(&["status", id], None, true)["completed"], 1);
            continue;
        }
        if state == "missing" {
            fs::remove_file(dir.join("status.json")).unwrap();
            test.cli(&["recover"], Some(&json!({"id":row})), true);
            let report = test.cli(&["status", row], None, true);
            assert_eq!(report["delivery"]["state"], "complete");
            assert!(report["submitted"].is_null());
            assert_eq!(report["generation_missing"], true);
            for raw in ["{", "[]", "{}"] {
                let file = dir.join("status.json");
                fs::write(&file, raw).unwrap();
                let recovered = test.cli(&["recover"], Some(&json!({"id":row})), true);
                assert_eq!(recovered["generation_damaged"], true);
                assert_eq!(fs::read_to_string(file).unwrap(), raw);
                let current = test.cli(&["status", row], None, true);
                assert_eq!(current["state"], "submission_uncertain");
                assert_eq!(current["files"][0]["media_id"], json!(media));
                assert_eq!(
                    current["files"][0]["path"],
                    json!(path.canonicalize().unwrap())
                );
                assert!(current["submitted"].is_null());
                assert_eq!(test.call(&["status", id], None, true)["completed"], 0);
            }
            assert_eq!(test.call(&["status", id], None, true)["completed"], 0);
            continue;
        }
        let active = fs::File::create(dir.join("active")).unwrap();
        active.lock().unwrap();
        let recover = || test.cli(&["recover"], Some(&json!({"id":row})), count == 1);
        let busy = test.cli(&["recover"], Some(&json!({"id":row})), false);
        assert_eq!(busy["code"], "job_active");
        assert!(!dir.join("delivery/status.json").exists());
        assert_eq!(test.call(&["status", id], None, true)["completed"], 0);
        drop(active);
        fs::create_dir(dir.join("delivery")).unwrap();
        fs::write(
            dir.join("delivery/status.json"),
            json!({"id":row,"state":"complete","recovered":true,"files":[],"project":project})
                .to_string(),
        )
        .unwrap();
        assert_eq!(test.cli(&["status", row], None, true)["state"], state);
        assert_eq!(test.call(&["status", id], None, true)["completed"], 0);
        let queue = test.root().join("batches").join(id).join("queue.json");
        let saved = fs::read(&queue).unwrap();
        let mut wrong: Value = serde_json::from_slice(&saved).unwrap();
        let mut extra = wrong.clone();
        extra.as_object_mut().unwrap().remove("digests");
        extra["jobs"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":Uuid::new_v4(),"mode":"image","max_credits":0}));
        fs::write(&queue, extra.to_string()).unwrap();
        assert!(
            test.call(&["plan"], Some(&batch), false)["detail"]
                .as_str()
                .unwrap()
                .contains("row count")
        );
        wrong["jobs"][0]["mode"] = json!("video");
        fs::write(&queue, wrong.to_string()).unwrap();
        assert!(
            test.cli(&["recover"], Some(&json!({"id":row})), false)["detail"]
                .as_str()
                .unwrap()
                .contains("does not match")
        );
        fs::write(queue, saved).unwrap();
        let original = fs::read(dir.join("status.json")).unwrap();
        let target = test.0.join("wrong.png");
        for conflict in [
            json!({"project":Uuid::new_v4()}),
            json!({"diagnostics":{"media_ids":[Uuid::new_v4()]}}),
            json!({"media_id":media,"workflow_id":Uuid::new_v4()}),
            json!({"requested":3}),
        ] {
            let mut receipt: Value = serde_json::from_slice(&original).unwrap();
            receipt
                .as_object_mut()
                .unwrap()
                .extend(conflict.as_object().unwrap().clone());
            fs::write(dir.join("status.json"), receipt.to_string()).unwrap();
            let failure = test.cli(&["recover"], Some(&json!({"id":row,"out":target})), false);
            assert!(failure["detail"].as_str().unwrap().contains("conflicts"));
            assert!(!target.exists());
            assert_eq!(test.call(&["status", id], None, true)["completed"], 0);
        }
        if state == "submission_uncertain" {
            let mut warning: Value = serde_json::from_slice(&original).unwrap();
            warning["code"] = json!("flow_security_warning");
            fs::write(dir.join("status.json"), warning.to_string()).unwrap();
            assert_eq!(
                test.call(&["status", id], None, true)["code"],
                "flow_security_warning"
            );
        } else {
            fs::write(dir.join("status.json"), original).unwrap();
        }
        let recovered = recover();
        if state == "submission_uncertain" {
            for value in [
                recovered,
                test.call(&["status", id], None, true),
                test.cli(&["status", row], None, true),
            ] {
                assert_eq!(value["code"], "flow_security_warning");
                assert_eq!(value["next"], "inspect_flow");
            }
        }
        assert_eq!(
            test.call(&["status", id], None, true)["state"],
            if count == 1 { "ready" } else { "partial" }
        );
        let result = test.cli(&["status", row], None, true);
        assert_eq!(result["credits"], 3);
        assert_eq!(result["generation"]["state"], state);
        if count == 2 {
            assert_eq!(result["state"], "partial");
            let manifest = dir.join("media.json");
            let original = fs::read(&manifest).unwrap();
            let mut catalog: Value = serde_json::from_slice(&original).unwrap();
            let other = Uuid::new_v4();
            catalog["items"]
                .as_array_mut()
                .unwrap()
                .push(json!({"media_id":other}));
            let status = dir.join("status.json");
            let initial = fs::read(&status).unwrap();
            fs::write(&status,json!({"id":row,"state":"partial","files":result["files"],"project":project,"requested":2}).to_string()).unwrap();
            fs::write(&manifest, catalog.to_string()).unwrap();
            let pending = test.call(&["status", id], None, true);
            assert_eq!(pending["next"], "recover");
            test.call(&["accept-partial", id], None, false);
            fs::write(status, initial).unwrap();
            fs::write(manifest, original).unwrap();
            let saved = fs::read(dir.join("status.json")).unwrap();
            fs::write(
                dir.join("status.json"),
                json!({"id":Uuid::new_v4(),"state":"partial"}).to_string(),
            )
            .unwrap();
            test.cli(&["status", row], None, false);
            test.call(&["accept-partial", id], None, false);
            fs::write(dir.join("status.json"), saved).unwrap();
            let moved = dir.join("moved.png");
            fs::rename(&path, &moved).unwrap();
            test.call(&["accept-partial", id], None, false);
            fs::rename(moved, path).unwrap();
            test.call(&["accept-partial", id], None, true);
        } else {
            assert_eq!(result["state"], "complete");
            fs::write(&checkpoint, r#"[0,"submitting"]"#).unwrap();
            let delivery = dir.join("delivery/status.json");
            let saved = fs::read(&delivery).unwrap();
            fs::write(&delivery, "{").unwrap();
            let damaged = test.cli(&["status", row], None, true);
            assert_eq!(damaged["delivery_damaged"], true);
            assert_eq!(damaged["credits"], 3);
            assert_eq!(damaged["state"], state);
            assert_eq!(test.call(&["status", id], None, true)["completed"], 0);
            fs::write(delivery, saved).unwrap();
            let moved = dir.join("moved.png");
            fs::rename(&path, &moved).unwrap();
            let progress = test.cli(
                &[
                    "status",
                    "--progress",
                    batch["jobs"][1]["id"].as_str().unwrap(),
                ],
                None,
                true,
            );
            assert_eq!(progress["progress_only"], true);
            assert_eq!(progress["batch_state"], "submitting");
            let blocked = test.call(&["status", id], None, true);
            assert_eq!(blocked["code"], "row_verification_failed");
            assert_eq!(blocked["stdin"]["id"], row);
            fs::rename(moved, &path).unwrap();
            assert_eq!(test.call(&["status", id], None, true)["completed"], 1);
            fs::write(&checkpoint, r#"[1,"ready"]"#).unwrap();
            let pending = test.cli(
                &["status", batch["jobs"][1]["id"].as_str().unwrap()],
                None,
                true,
            );
            assert_eq!(pending["next"], "resume_batch");
            assert_eq!(pending["command"], "gflow-rs batch run");
            let ready = test.call(&["status", id], None, true);
            let next = if state == "submission_uncertain" {
                "inspect_flow"
            } else {
                "resume_batch"
            };
            assert_eq!(
                (&ready["state"], &ready["next"]),
                (&json!("ready"), &json!(next))
            );
            assert!(pending.get("blocked_by").is_none());
            fs::write(
                dir.join("status.json"),
                json!({"id":row,"project":project,"state":"complete","files":[{"path":"old.png"}]})
                    .to_string(),
            )
            .unwrap();
            let latest = test.cli(
                &["recover"],
                Some(&json!({"id":row,"out":test.0.canonicalize().unwrap().join("second.png")})),
                true,
            );
            let current = test.cli(&["status", row], None, true);
            assert_eq!(current["files"], latest["files"]);
            let progress = test.cli(&["status", "--progress", row], None, true);
            assert_eq!(progress["state"], "complete");
            assert!(progress.get("files").is_none());
            let bytes = fs::read(&path).unwrap();
            test.cli(&["recover"], Some(&json!({"id":row})), true);
            fs::write(&path, "corrupt").unwrap();
            let backup = test.cli(&["status", row], None, true);
            assert_eq!(backup["files"][0]["source"], "external");
            test.cli(
                &["recover"],
                Some(&json!({"id":row,"out":test.0.canonicalize().unwrap().join("second.png")})),
                true,
            );
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert_eq!(current["generation"]["files"][0]["path"], "old.png");
            fs::write(test.0.join("second.png"), "changed").unwrap();
            let changed = test.cli(&["status", row], None, true);
            assert_eq!(changed["delivery_unavailable"], true);
            assert_eq!(changed["files"][0]["source"], "cache");
            fs::remove_file(test.0.join("second.png")).unwrap();
            let moved = test.cli(&["status", row], None, true);
            assert_eq!(moved["delivery_unavailable"], true);
            assert_eq!(moved["files"][0]["source"], "cache");
            assert!(std::path::Path::new(moved["files"][0]["path"].as_str().unwrap()).is_file());
        }
        assert_eq!(test.call(&["status", id], None, true)["completed"], 1);
        assert_eq!(test.call(&["plan"], Some(&batch), true)["completed"], 1);
    }
}

#[test]
fn cancelled_batch_stays_cancelled_after_delivery_and_restart() {
    let test = Sandbox::new();
    let batch = manifest();
    test.call(&["run"], Some(&batch), false);
    let id = batch["id"].as_str().unwrap();
    let row = batch["jobs"][0]["id"].as_str().unwrap();
    let next = batch["jobs"][1]["id"].as_str().unwrap();
    let waiting = test.cli(&["status", next], None, true);
    assert_eq!(waiting["state"], "queued");
    assert_eq!(waiting["batch_state"], "blocked");
    assert_eq!(waiting["blocked_by"], row);
    assert_eq!(waiting["next"], "inspect_batch");
    let index = test.root().join("batches");
    test.call(&["plan"], Some(&manifest()), true);
    assert!(index.join("indexed-v3").exists());
    let orphan = Uuid::new_v4();
    let stale = index.join(format!("{orphan}.queued"));
    fs::write(&stale, Uuid::parse_str(id).unwrap().as_bytes()).unwrap();
    test.cli(
        &["plan", "image"],
        Some(&json!({"id":orphan,"prompt":"local"})),
        true,
    );
    assert!(!stale.exists());
    fs::remove_file(index.join(format!("{next}.queued"))).unwrap();
    let other = json!({"jobs":[batch["jobs"][1]]});
    test.call(&["plan"], Some(&other), false);
    test.call(&["run"], Some(&other), false);
    test.cli(
        &["plan", "image"],
        Some(&json!({"id":next,"prompt":"x"})),
        false,
    );
    assert_eq!(test.cli(&["status", next], None, true)["batch_id"], id);
    let checkpoint = test.root().join("batches").join(id).join("checkpoint.json");
    for accepted in [json!([next]), json!([row, row])] {
        fs::write(&checkpoint, json!([1, "ready", accepted]).to_string()).unwrap();
        test.call(&["status", id], None, false);
    }
    fs::write(&checkpoint, r#"[0,"submitting"]"#).unwrap();
    let dir = test.root().join(row);
    fs::create_dir_all(dir.join("active")).unwrap();
    let cancelled = test.call(&["cancel", id], None, true);
    assert_eq!(cancelled["state"], "cancel_requested");
    assert!(cancelled["warning"].is_string());
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(checkpoint).unwrap()).unwrap(),
        json!([0, "cancel_requested", []])
    );
    fs::remove_dir(dir.join("active")).unwrap();
    fs::write(
        dir.join("status.json"),
        json!({"id":row,"state":"submission_uncertain"}).to_string(),
    )
    .unwrap();
    let waiting = test.call(&["status", id], None, true);
    assert_eq!(waiting["jobs"][0]["state"], "submission_uncertain");
    let media = Uuid::new_v4();
    let project = &batch["jobs"][0]["project"];
    fs::write(
        dir.join("status.json"),
        json!({"state":"delivery_failed","id":row,"project":project,"credits":0,"submitted":true})
            .to_string(),
    )
    .unwrap();
    fs::write(dir.join("media.json"),json!({"id":row,"project":project,"mode":"image","aspect":"16:9","count":1,"items":[{"media_id":media}]}).to_string()).unwrap();
    image::RgbImage::new(320, 180)
        .save(dir.join(format!("{media}.png")))
        .unwrap();
    assert_eq!(
        test.call(&["run"], Some(&batch), true)["state"],
        "cancelled"
    );
    test.cli(&["recover"], Some(&json!({"id":row})), true);
    let status = test.cli(&["status", row], None, true);
    assert_eq!(status["submitted"], true);
    assert_eq!(status["delivery"]["submitted"], false);
    assert_eq!(
        test.call(&["run"], Some(&batch), true)["jobs"][1]["state"],
        "cancelled"
    );
    assert!(
        !test
            .root()
            .join("batches")
            .join(format!("{next}.claim"))
            .exists()
    );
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
    assert_eq!(test.call(&["status", id], None, true)["state"], "blocked");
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
    for args in [
        ["plan", "image", "--help"],
        ["video", "--no-wait", "--help"],
        ["image", "--no-wait", "-h"],
    ] {
        assert!(test.cli(&args, None, true)["usage"].is_string());
    }
    assert!(!test.root().join("batches").exists());
    let reply = test.cli(&["image", "--no-wait", "PRIVATE_BATCH_PROMPT"], None, true);
    assert_eq!(
        test.cli(&["status", reply["id"].as_str().unwrap()], None, true)["batch_id"],
        reply["batch_id"]
    );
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
    let file = test.0.join("ref.png");
    image::RgbImage::new(32, 32).save(&file).unwrap();
    let last = test.root().join("last-project");
    fs::create_dir(&last).unwrap();
    let project = Uuid::new_v4();
    let remember =
        |id: Uuid| fs::write(last.join("status.json"), json!({"project":id}).to_string()).unwrap();
    remember(project);
    let invalid = json!({"mode":"image","prompt":"two","ref_ids":[project]});
    test.cli(
        &["plan", "image"],
        Some(&json!({"prompt":"one","ref_ids":[project]})),
        false,
    );
    test.call(
        &["plan"],
        Some(&json!({"jobs":[{"mode":"image","prompt":"one"},invalid]})),
        false,
    );
    let manifest = json!({"id":Uuid::new_v4(),"jobs":[{"mode":"image","prompt":"one"},{"mode":"image","prompt":"two","refs":[file]}]});
    let plan = test.call(&["plan"], Some(&manifest), true);
    assert_ne!(plan["jobs"][0]["id"], plan["jobs"][1]["id"]);
    assert_eq!(plan, test.call(&["plan"], Some(&manifest), true));
    assert!(!test.root().join("queue").exists());
    test.call(&["run"], Some(&manifest), false);
    let dir = test
        .root()
        .join("batches")
        .join(manifest["id"].as_str().unwrap());
    fs::write(dir.join("checkpoint.json"), r#"[1,"ready"]"#).unwrap();
    remember(Uuid::new_v4());
    let resumed = test.call(&["plan"], Some(&manifest), true);
    assert_eq!(resumed["default_project"], json!(project));
    image::RgbImage::new(31, 32).save(&file).unwrap();
    for action in ["plan", "run"] {
        let error = test.call(&[action], Some(&manifest), false);
        assert!(
            error["detail"]
                .as_str()
                .unwrap()
                .contains("reference content changed")
        );
    }
}
