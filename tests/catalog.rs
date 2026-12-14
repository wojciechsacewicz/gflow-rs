use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use uuid::Uuid;

fn invoke(home: &Path, op: &str, input: &Value, ok: bool) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_gflow-rs"))
        .current_dir(home)
        .env("HOME", home)
        .env_remove("GFLOW_RS_BROWSER")
        .arg(op)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{input}").unwrap();
    let output = child.wait_with_output().unwrap();
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(output.status.success(), ok, "{reply}");
    if reply["state"] == "partial" {
        assert_eq!(output.status.code(), Some(2));
    }
    reply
}
#[test]
fn recover_a_real_cached_image_without_a_browser_or_resubmission() {
    let home = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let root = home.join(".local/share/gflow-rs");
    let (project, id, media_id) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let dir = root.join(id.to_string());
    fs::create_dir_all(&dir).unwrap();
    let record = json!({"id":id,"project":project,"mode":"image","aspect":"16:9","count":1,"items":[{"media_id":media_id}]});
    fs::write(dir.join("media.json"), record.to_string()).unwrap();
    let source = dir.join(format!("{media_id}.png"));
    image::RgbImage::new(320, 180).save(&source).unwrap();
    let bad = Uuid::new_v4();
    let corrupt = root.join(bad.to_string());
    fs::create_dir(&corrupt).unwrap();
    fs::write(corrupt.join("media.json"), "{").unwrap();
    let list = invoke(&home, "library", &json!({"project":project}), true);
    assert_eq!(list["damaged_jobs"], json!([bad]));
    assert_eq!(list["items"][0]["media_id"], json!(media_id));
    let damaged_media = Uuid::new_v4();
    fs::write(corrupt.join("media.json"),json!({"id":bad,"project":project,"mode":"image","aspect":"16:9","count":1,"items":[{"media_id":damaged_media,"bytes":42}]}).to_string()).unwrap();
    fs::write(corrupt.join(format!("{damaged_media}.png")), b"broken").unwrap();
    let list = invoke(&home, "library", &json!({"project":project}), true);
    assert_eq!(list["damaged_jobs"], json!([bad]));
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    fs::write(corrupt.join("media.json"), "{").unwrap();
    let out = home.join("new/exports.v1");
    let job = json!({"id":id,"out_dir":"new/exports.v1"});
    let status = dir.join("status.json");
    fs::write(
        &status,
        json!({"id":id,"project":Uuid::new_v4(),"state":"delivery_failed"}).to_string(),
    )
    .unwrap();
    invoke(&home, "recover", &job, false);
    assert!(!out.exists() && !dir.join("delivery/status.json").exists());
    fs::remove_file(status).unwrap();
    fs::write(dir.join("delivery"), "blocked").unwrap();
    let unsaved = invoke(&home, "recover", &job, false);
    assert_eq!(unsaved["code"], "status_write_failed");
    assert_eq!(unsaved["status_write_failed"], true);
    assert_eq!(unsaved["id"], json!(id));
    assert_eq!(unsaved["files"][0]["media_id"], json!(media_id));
    fs::remove_file(dir.join("delivery")).unwrap();
    let receipt = invoke(&home, "recover", &job, true);
    assert_eq!(receipt["state"], "complete");
    assert_eq!(receipt["submitted"], false);
    assert_eq!(
        fs::read(out.join(format!("{media_id}.png"))).unwrap(),
        fs::read(&source).unwrap()
    );
    invoke(&home, "recover", &job, true);
    let mismatch = json!({"project":project,"id":id,"out":"art.jpg"});
    let renamed = invoke(&home, "recover", &mismatch, true);
    assert_eq!(renamed["files"][0]["path"], "art.png");
    assert!(!home.join("art.jpg").exists());
    invoke(&home, "recover", &mismatch, true);
    fs::write(home.join("art.png"), b"keep").unwrap();
    invoke(&home, "recover", &mismatch, false);
    assert_eq!(fs::read(home.join("art.png")).unwrap(), b"keep");
    invoke(
        &home,
        "recover",
        &json!({"project":Uuid::new_v4(),"id":id}),
        false,
    );
    let request = json!({"media_id":media_id,"out":"poster.png"});
    let file = invoke(&home, "download", &request, true);
    invoke(&home, "download", &request, true);
    assert_eq!(file["files"][0]["width"], 320);
    assert_eq!(file["damaged_jobs"], json!([bad]));
    let saved = fs::read(&source).unwrap();
    image::RgbImage::from_pixel(320, 180, image::Rgb([1, 2, 3]))
        .save(&source)
        .unwrap();
    for (command, args) in [
        ("download", json!({"media_id":media_id})),
        ("recover", json!({"id":id})),
    ] {
        assert!(
            invoke(&home, command, &args, false)["detail"]
                .as_str()
                .unwrap()
                .contains("media bytes differ")
        );
    }
    fs::write(&source, saved).unwrap();
    fs::write(home.join("poster.png"), b"mine").unwrap();
    invoke(&home, "download", &request, false);
    assert_eq!(fs::read(home.join("poster.png")).unwrap(), b"mine");
    assert_ne!(fs::read(&source).unwrap(), b"mine");
    invoke(
        &home,
        "download",
        &json!({"project":project,"media_id":media_id,"out":"clip.mp4"}),
        false,
    );
    invoke(
        &home,
        "download",
        &json!({"project":project,"media_id":media_id,"aspect":"1:1"}),
        false,
    );
    let second = Uuid::new_v4();
    let mut expanded = record.clone();
    expanded["count"] = json!(2);
    expanded["items"]
        .as_array_mut()
        .unwrap()
        .push(json!({"media_id":second}));
    let mut first = file["files"][0].clone();
    let external = home.join("kept.png");
    fs::copy(&source, &external).unwrap();
    first["path"] = json!(external.canonicalize().unwrap());
    let mut other = first.clone();
    other["media_id"] = json!(second);
    let sibling = dir.join(format!("{second}.png"));
    other["path"] = json!(sibling);
    fs::copy(&source, &sibling).unwrap();
    fs::write(dir.join("media.json"), expanded.to_string()).unwrap();
    fs::write(
        dir.join("status.json"),
        json!({"id":id,"project":project,"state":"complete","files":[first,other]}).to_string(),
    )
    .unwrap();
    let cached = json!({"id":id});
    invoke(&home, "recover", &cached, true);
    let receipt: Value =
        serde_json::from_slice(&fs::read(dir.join("delivery/status.json")).unwrap()).unwrap();
    assert_eq!(receipt["files"][0]["external_path"], first["path"]);
    fs::write(&source, b"broken").unwrap();
    fs::write(&sibling, b"broken").unwrap();
    let partial = invoke(&home, "recover", &cached, false);
    assert_eq!(partial["code"], "cache_damaged");
    assert_eq!(partial["next"], "recover_with_repair");
    assert_eq!(partial["files"][0]["media_id"], json!(media_id));
    assert_eq!(fs::read(&source).unwrap(), fs::read(&external).unwrap());
    fs::copy(&source, &sibling).unwrap();
    fs::write(&source, b"broken").unwrap();
    fs::remove_file(external).unwrap();
    let partial = invoke(&home, "recover", &cached, false);
    assert_eq!(partial["files"][0]["media_id"], json!(second));
    assert_eq!(partial["missing_ids"], json!([media_id]));
    let mut warning: Value =
        serde_json::from_slice(&fs::read(dir.join("status.json")).unwrap()).unwrap();
    warning["code"] = json!("flow_security_warning");
    fs::write(dir.join("status.json"), warning.to_string()).unwrap();
    let blocked = invoke(&home, "recover", &cached, false);
    assert_eq!(blocked["code"], "flow_security_warning");
    assert_eq!(blocked["next"], "inspect_flow");
    fs::remove_file(dir.join("status.json")).unwrap();
    fs::write(dir.join("media.json"), record.to_string()).unwrap();
    image::RgbImage::new(128, 128).save(&source).unwrap();
    invoke(&home, "recover", &json!({"project":project,"id":id}), false);
    assert!(!root.join("queue").exists());
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn recover_one_known_clip_preserving_its_version_and_original_status() {
    let home = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let root = home.join(".local/share/gflow-rs");
    let (project, id, media_id, version) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    );
    let dir = root.join(id.to_string());
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir(root.join("queue")).unwrap();
    let status = json!({"id":id,"state":"submission_uncertain","retry":false}).to_string();
    fs::write(dir.join("status.json"), &status).unwrap();
    let source = dir.join(format!("{media_id}.mp4"));
    let made = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x180",
            "-frames:v",
            "2",
            "-c:v",
            "libx264",
            "-threads",
            "1",
        ])
        .arg(&source)
        .status()
        .unwrap();
    assert!(made.success());
    let bytes = source.metadata().unwrap().len();
    let mut record = json!({"id":id,"project":project,"mode":"video","aspect":"16:9","count":2,"items":[{"media_id":media_id,"workflow_id":version,"bytes":bytes}]});
    fs::write(dir.join("media.json"), record.to_string()).unwrap();
    let job = json!({"project":project,"id":id});
    let receipt = invoke(&home, "recover", &job, false);
    assert_eq!(receipt["state"], "partial");
    assert_eq!(receipt["missing"], 1);
    assert_eq!(receipt["files"][0]["workflow_id"], json!(version));
    assert_eq!(receipt["files"][0]["height"], 180);
    let request = json!({"project":project,"media_id":media_id,"out":"clip.mp4"});
    invoke(&home, "download", &request, true);
    assert_eq!(
        fs::read(home.join("clip.mp4")).unwrap(),
        fs::read(&source).unwrap()
    );
    record["items"][0]["bytes"] = json!(bytes + 1);
    fs::write(dir.join("media.json"), record.to_string()).unwrap();
    invoke(&home, "recover", &job, false);
    fs::remove_file(&source).unwrap();
    let stopped = invoke(&home, "recover", &job, false);
    assert_eq!(stopped["retry"], false);
    assert_eq!(fs::read_to_string(dir.join("status.json")).unwrap(), status);
    assert!(!root.join("worker.sock").exists());
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn imported_ids_never_read_an_unrelated_job_directory() {
    let home = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let root = home.join(".local/share/gflow-rs");
    let (project, id) = (Uuid::new_v4(), Uuid::new_v4());
    let dir = root.join(id.to_string());
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir(root.join("queue")).unwrap();
    fs::write(dir.join("status.json"), "reserved").unwrap();
    image::RgbImage::new(200, 200)
        .save(dir.join(format!("{id}.png")))
        .unwrap();
    let request =
        json!({"project":project,"media_id":id,"mode":"image","aspect":"1:1","out":"copy.png"});
    let stopped = invoke(&home, "download", &request, false);
    assert_eq!(stopped["retry"], false);
    let imported = root.join("downloads").join(project.to_string());
    fs::create_dir_all(&imported).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&dir, imported.join(id.to_string())).unwrap();
    invoke(&home, "download", &request, false);
    assert!(!home.join("copy.png").exists());
    assert_eq!(
        fs::read_to_string(dir.join("status.json")).unwrap(),
        "reserved"
    );
    fs::remove_dir_all(&home).unwrap();
}
