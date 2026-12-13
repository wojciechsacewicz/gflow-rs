use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use uuid::Uuid;

fn cli(home: &Path, args: &[&str], input: Value, ok: bool) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_gflow-rs"))
        .args(args)
        .env("HOME", home)
        .env_remove("GFLOW_RS_VIDEO_BUDGET")
        .current_dir(home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{input}").unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.success(), ok, "{:?}", out.stdout);
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn existing_project_assets_count_toward_the_same_limits() {
    let home = std::env::temp_dir().join(Uuid::new_v4().to_string());
    std::fs::create_dir(&home).unwrap();
    let ids = (0..14).map(|_| Uuid::new_v4()).collect::<Vec<_>>();
    let mut job = json!({"project":Uuid::new_v4(),"prompt":"PRIVATE_PROMPT","ref_ids":ids,"characters":["Photographer"]});
    cli(&home, &["plan", "image"], job.clone(), false);
    job["ref_ids"] = json!(&ids[..6]);
    for mode in ["image", "video"] {
        let plan = cli(&home, &["plan", mode], job.clone(), true);
        assert_eq!(plan["refs"], 7);
        assert_eq!(plan["submitted"], false);
        assert!(!plan.to_string().contains("PRIVATE_PROMPT"));
        assert!(!plan.to_string().contains("Photographer"));
    }
    job["frame_ids"] = json!(&ids[..2]);
    cli(&home, &["plan", "video"], job.clone(), false);
    job["ref_ids"] = json!([]);
    job["characters"] = json!([]);
    cli(&home, &["plan", "image"], job.clone(), false);
    let plan = cli(&home, &["plan", "video"], job.clone(), true);
    assert_eq!(plan["frames"], 2);
    job["duration"] = json!(11);
    cli(&home, &["plan", "video"], job, false);
    assert!(!home.join(".local/share/gflow-rs/worker.sock").exists());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn duplicate_upload_never_starts_a_browser() {
    let home = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let root = home.join(".local/share/gflow-rs");
    std::fs::create_dir_all(&root).unwrap();
    let path = home.join("private.png");
    image::RgbImage::new(32, 32).save(&path).unwrap();
    let id = Uuid::new_v4();
    std::fs::create_dir(root.join(id.to_string())).unwrap();
    let req = json!({"project":Uuid::new_v4(),"id":id,"path":path});
    let result = cli(&home, &["upload"], req, false);
    assert!(
        result["detail"]
            .as_str()
            .unwrap()
            .contains("duplicate job id")
    );
    assert_eq!(result["retry"], false);
    assert!(!root.join("worker.sock").exists());
    assert!(!root.join("queue").exists());
    std::fs::remove_dir_all(home).unwrap();
}
