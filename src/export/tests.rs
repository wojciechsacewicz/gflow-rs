use super::*;

fn target(mode: &str, size: &str, cap: u32) -> Result<Request> {
    Request::parse(
        &json!({"project":Uuid::new_v4(),"media_id":Uuid::new_v4(),"id":Uuid::new_v4(),
        "mode":mode,"resolution":size,"max_credits":cap}),
    )
}
#[test]
fn no_export_on_ambiguous_disabled_or_over_budget_selection() -> Result<()> {
    let job = target("video", "4k", 50)?;
    for (enabled, ambiguous, credits, approved) in [
        (true, false, None, false),
        (true, false, Some(50), true),
        (true, false, Some(51), false),
        (false, false, Some(10), false),
        (true, true, Some(10), false),
    ] {
        let row =
            json!({"resolution":"4K","enabled":enabled,"ambiguous":ambiguous,"credits":credits});
        assert_eq!(job.offer(&json!({"offers":[row]})).is_ok(), approved);
        assert!(job.offer(&json!({"offers":[row,row]})).is_err());
    }
    let mut job = target("image", "8K", 0)?;
    let mut options =
        json!({"offers":[{"resolution":"4K","enabled":true,"ambiguous":false,"credits":null}]});
    assert!(job.offer(&options).is_err());
    options["offers"][0]["resolution"] = json!("8K");
    assert!(job.offer(&options).is_err());
    options["offers"][0]["credits"] = json!(0);
    job.offer(&options)?;
    job.allow_unpriced = true;
    options["offers"][0]["credits"] = Value::Null;
    job.offer(&options)?;
    options["offers"][0]["credits"] = json!(1);
    assert!(job.offer(&options).is_err());
    Ok(())
}

#[test]
fn mp4_export_checks_short_side_before_installing() -> Result<()> {
    let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
    fs::create_dir(&root)?;
    let input = root.join("clip.mp4");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=size=720x1280",
            "-frames:v",
            "1",
            "-c:v",
            "libx264",
            "-threads",
            "1",
        ])
        .arg(&input)
        .status()?;
    ensure!(status.success(), "cannot generate test clip");
    assert!(store(&target("video", "1080p", 0)?, &input, &root).is_err());
    let mut job = target("video", "720p", 0)?;
    let dest = root.join("other.mp4");
    job.out = Some(dest.clone());
    let partial = root.join("clip.mp4.crdownload");
    fs::write(&partial, b"chrome temporary contents")?;
    assert!(downloaded(&root)?.is_none());
    fs::remove_file(partial)?;
    let saved = store(&job, &input, &root)?;
    assert_eq!(saved["width"], 720);
    assert_eq!(saved["height"], 1280);
    fs::write(&dest, b"concurrent writer")?;
    let result = deliver(&job, &root, job.report(), saved)
        .unwrap_err()
        .downcast::<diagnostics::JobReport>()?
        .0;
    assert_eq!(result["state"], "delivery_failed");
    assert_eq!(result["output_saved"], false);
    assert!(result["output_error"].is_string());
    assert_eq!(fs::read(dest)?, b"concurrent writer");
    let report: Value = serde_json::from_slice(&fs::read(root.join("status.json"))?)?;
    assert_eq!(report, result);
    fs::create_dir(root.join("pending"))?;
    job.out = None;
    let failed = deliver(&job, &root, job.report(), report["files"][0].clone())?;
    assert_eq!(failed["files"], report["files"]);
    assert_eq!(failed["status_write_failed"], true);
    assert_eq!(failed["submitted"], true);
    assert_eq!(failed["retry"], false);
    assert!(Path::new(report["files"][0]["path"].as_str().unwrap()).exists());
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
#[ignore = "real Chrome download, requires loopback-only network namespace"]
fn chrome_download_keeps_verified_original_bytes() -> Result<()> {
    #[cfg(target_os = "linux")]
    ensure!(
        fs::read_to_string("/proc/net/dev")?
            .lines()
            .skip(2)
            .all(|s| s.trim_start().starts_with("lo:")),
        "expected isolation"
    );
    for mode in [browser::Mode::Headed, browser::Mode::Headless]
        .into_iter()
        .filter(|mode| cfg!(target_os = "linux") || *mode == browser::Mode::Headless)
    {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        crate::platform::directory().create(&root)?;
        let stage = root.join("incoming");
        fs::create_dir(&stage)?;
        let mut b = Browser::launch(
            None,
            mode,
            root.join("profile"),
            fs::File::create(root.join("lock"))?,
            "about:blank",
        )?;
        download_path(&mut b, &stage)?;
        b.eval(
            r#"(async()=>{
            const canvas=document.createElement('canvas')
            canvas.width=2048
            canvas.height=1536
            const c=canvas.getContext('2d')
            c.fillStyle='#3873ea'
            c.fillRect(0,0,canvas.width,canvas.height)
            const blob=await new Promise(r=>canvas.toBlob(r))
            const a=document.createElement('a')
            a.href=URL.createObjectURL(blob)
            a.download='sky.png'
            document.body.append(a)
            a.click()
            return true
        })()"#,
        )?;
        let start = Instant::now();
        let path = loop {
            if let Some(path) = downloaded(&stage)? {
                break path;
            }
            ensure!(
                start.elapsed() < Duration::from_secs(8),
                "missing native download"
            );
            std::thread::sleep(Duration::from_millis(25));
        };
        let original = fs::read(&path)?;
        assert!(store(&target("image", "8K", 0)?, &path, &root).is_err());
        let saved = store(&target("image", "2K", 0)?, &path, &root)?;
        assert_eq!(saved["width"], 2048);
        assert_eq!(fs::read(saved["path"].as_str().unwrap())?, original);
        drop(b);
        fs::remove_dir_all(root)?;
    }
    Ok(())
}

#[test]
#[ignore = "real Chromium controls on a loopback-only test page"]
fn export_menu_requires_the_exact_enabled_offer_and_same_price() -> Result<()> {
    let target = target("video", "4K", 50)?;
    let mut spec = target.report();
    let page = format!(
        r#"<!doctype html>
        <button class="settings-trigger-button">Settings</button>
        <flow-video-tile>
          <button data-media-id="{}" onclick="document.querySelector('#show').hidden=false">Clip</button>
        </flow-video-tile>
        <button hidden id="show" onclick="document.querySelector('#sizes').hidden=false">
          <mat-icon>download</mat-icon>
        </button>
        <div id="sizes" hidden onclick="window.clicked=event.target.id">
          <button role="menuitem" id="large">14K</button>
          <button role="menuitem" id="disabled" aria-disabled="true">Upscaled (1080p)</button>
          <button role="menuitem" id="paid">4K (50)</button>
        </div>"#,
        target.media_id
    );
    let (mut b, origin) = browser::serve_test_page(page, target.project, browser::Mode::Headless)?;
    let script = include_str!("menu.js").replace("https://flow.google.com", &origin);
    let js = |step: &str, spec: &Value| {
        format!(
            "({script})({}, {spec}, {})",
            json!(step),
            include_str!("../credits.js")
        )
    };
    let options = b.eval(&js("open", &spec))?;
    assert_eq!(options["offers"][1]["ambiguous"], false);
    assert_eq!(target.offer(&options)?["credits"], 50);
    for (label, want) in [
        ("Generating will use 0 credits", 0),
        ("Uses 20 credits", 20),
        ("Zużywa 20 kredytów", 20),
        ("20 credits per generation", 20),
        ("20 credits per video", 40),
        ("Cost: 20", 20),
        ("Costs 20 credits", 20),
        ("Credits: 20", 20),
        ("Kosztuje 20 kredytów", 20),
        ("Free", 0),
        ("Bezpłatnie", 0),
        ("10 kredytu", 10),
    ] {
        assert_eq!(
            b.eval(&format!(
                "({})({},2).credits",
                include_str!("../credits.js"),
                json!(label)
            ))?,
            want
        );
    }
    spec["credits"] = json!(50);
    spec["detail_path"] = options["detail_path"].clone();
    let mut changed = spec.clone();
    changed["project"] = json!(Uuid::new_v4());
    assert_eq!(
        b.eval(&js("submit", &changed))?["error"],
        "export target changed"
    );
    changed = spec.clone();
    changed["detail_path"] = json!("/other");
    assert_eq!(
        b.eval(&js("submit", &changed))?["error"],
        "export target changed"
    );
    changed = spec.clone();
    changed["resolution"] = json!("1080p");
    changed["credits"] = Value::Null;
    assert!(b.eval(&js("submit", &changed))?["error"].is_string());
    changed = spec.clone();
    changed["credits"] = Value::Null;
    for label in [
        "Paid",
        "Requires credits",
        "five credits",
        "~20 credits",
        "Free for now",
    ] {
        b.eval(&format!(
            "document.querySelector('#paid').textContent='4K {label}'"
        ))?;
        assert!(b.eval(&js("submit", &changed))?["error"].is_string());
    }
    for label in ["5%", "−5", "١0", "50%", "50.0", "50 0"] {
        b.eval(&format!(
            "document.querySelector('#paid').textContent='4K {label}'"
        ))?;
        assert!(b.eval(&js("submit", &spec))?["error"].is_string());
    }
    b.eval("document.querySelector('#paid').textContent='4K (51)'")?;
    assert!(b.eval(&js("submit", &spec))?["error"].is_string());
    assert_eq!(b.eval("window.clicked||null")?, Value::Null);
    b.eval("document.querySelector('#paid').textContent='2160p (50)'")?;
    assert_eq!(b.eval(&js("submit", &spec))?, true);
    assert_eq!(b.eval("window.clicked")?, "paid");
    Ok(())
}

#[test]
#[ignore = "real Chromium controls on a loopback-only test page"]
fn export_menu_handles_repeated_resolution_and_edit_uuid_route() -> Result<()> {
    let target = target("image", "2K", 0)?;
    let mut spec = target.report();
    let edit_id = Uuid::new_v4();
    let page = format!(
        r#"<!doctype html>
        <button class="settings-trigger-button">Settings</button>
        <flow-image-tile>
          <img data-media-id="{}" width="24" height="24"
            onclick="history.pushState(null,'','/project/{}/edit/{edit_id}');document.querySelector('#show').hidden=false">
        </flow-image-tile>
        <button hidden id="show" onclick="document.querySelector('#sizes').hidden=false">
          <mat-icon>download</mat-icon>
        </button>
        <div id="sizes" hidden onclick="window.clicked=event.target.id">
          <button role="menuitem" id="orig">2K Original size (2K)</button>
          <button role="menuitem" id="up4" disabled>4K Upscaled</button>
        </div>"#,
        target.media_id, target.project
    );
    let (mut b, origin) = browser::serve_test_page(page, target.project, browser::Mode::Headless)?;
    let script = include_str!("menu.js").replace("https://flow.google.com", &origin);
    let js = |step: &str, spec: &Value| {
        format!(
            "({script})({}, {spec}, {})",
            json!(step),
            include_str!("../credits.js")
        )
    };
    let options = b.eval(&js("open", &spec))?;
    assert_eq!(
        options["detail_path"],
        format!("/project/{}/edit/{edit_id}", target.project),
        "{options}"
    );
    assert_eq!(options["offers"][0]["resolution"], "2K");
    assert_eq!(options["offers"][0]["ambiguous"], false);
    assert_eq!(options["offers"][0]["credits"], Value::Null);
    spec["detail_path"] = options["detail_path"].clone();
    spec["credits"] = Value::Null;
    assert_eq!(b.eval(&js("submit", &spec))?, true);
    assert_eq!(b.eval("window.clicked")?, "orig");
    b.eval("document.querySelector('#orig').textContent='2K 4K'")?;
    assert_eq!(
        b.eval(&js("submit", &spec))?["error"],
        "ambiguous resolution"
    );
    Ok(())
}
