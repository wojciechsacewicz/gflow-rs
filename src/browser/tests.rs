use super::*;

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires an isolated network namespace and Chrome"]
fn chrome_blank_page_both_modes() -> Result<()> {
    ensure!(
        fs::read_to_string("/proc/net/dev")?
            .lines()
            .skip(2)
            .all(|s| s.trim_start().starts_with("lo:")),
        "run in an isolated network namespace"
    );
    for mode in [Mode::Headed, Mode::Headless] {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        crate::platform::directory().create(&root)?;
        let dir = root.join("profile");
        let mut browser = Browser::launch(
            None,
            mode,
            dir.clone(),
            fs::File::create(root.join("lock"))?,
            "about:blank",
        )?;
        assert_eq!(browser.eval("location.href")?, "about:blank");
        assert_eq!(browser.eval("Boolean(navigator.webdriver)")?, false);
        assert_eq!(
            browser.eval("matchMedia('(display-mode: browser)').matches")?,
            true
        );
        assert_eq!(
            browser
                .eval("window.outerWidth <= screen.width && window.outerHeight <= screen.height")?,
            true
        );
        let pid = browser.process.id();
        let children = fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"))?;
        let display = children.split_whitespace().find(|child| {
            fs::read_to_string(format!("/proc/{child}/comm")).is_ok_and(|s| s.trim() == "Xvfb")
        });
        assert_eq!(display.is_some(), mode == Mode::Headed);
        drop(browser);
        assert!(!dir.join("SingletonLock").is_symlink());
        if let Some(child) = display {
            for _ in 0..50 {
                if !PathBuf::from(format!("/proc/{child}")).exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(
                !PathBuf::from(format!("/proc/{child}")).exists(),
                "display left running"
            );
        }
        fs::remove_dir_all(root)?;
    }
    Ok(())
}

#[test]
fn ambiguous_requests_cannot_prove_a_specific_submit() {
    let project = Uuid::new_v4();
    let url = "https://flow.google.com/_/Flow/data/batchexecute?rpcids=ogiZ0b";
    assert_eq!(submit_count(&format!("{url}%2CZ9cAtf")), 2);
    for (suffix, body, expected) in [
        ("", project.to_string(), Some("ogiZ0b")),
        ("", String::new(), None),
        ("&rpcids=YhhmEf", project.to_string(), None),
        ("%2CiFxMud", project.to_string(), None),
        (
            "%2CiFxMud",
            format!(
                "f.req={}",
                json!([[["ogiZ0b", json!([project]).to_string()], ["iFxMud", "[]"]]])
            ),
            Some("ogiZ0b"),
        ),
        (
            ",iFxMud",
            format!(
                "f.req={}",
                json!([[["ogiZ0b", "[]"], ["iFxMud", json!([project]).to_string()]]])
            ),
            None,
        ),
    ] {
        let request = json!({"url":format!("{url}{suffix}"),"postData":body});
        assert_eq!(tracked_submit(&request, Some(project)), expected);
    }
}

pub(super) struct Fixture {
    root: PathBuf,
    pub(super) origin: String,
    posts: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    shutdown: std::sync::mpsc::Sender<()>,
    server: Option<std::thread::JoinHandle<()>>,
}

impl Fixture {
    fn new(html: String) -> Result<Self> {
        use std::{
            net::TcpListener,
            sync::{Arc, atomic::AtomicUsize, mpsc},
            thread,
        };
        #[cfg(target_os = "linux")]
        ensure!(
            fs::read_to_string("/proc/net/dev")?
                .lines()
                .skip(2)
                .all(|s| s.trim_start().starts_with("lo:")),
            "expected isolation"
        );
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let origin = format!("http://{}", listener.local_addr()?);
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        crate::platform::directory().create(&root)?;
        let (shutdown, done) = mpsc::channel();
        let posts = Arc::new(AtomicUsize::new(0));
        let received = posts.clone();
        let server = thread::spawn(move || {
            thread::scope(|scope| {
                loop {
                    let (client, _) = match listener.accept() {
                        Ok(conn) => conn,
                        Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                            if done.recv_timeout(Duration::from_millis(5)).is_ok() {
                                break;
                            }
                            continue;
                        }
                        Err(_) => break,
                    };
                    let html = &html;
                    let received = &received;
                    // Chromium can open an idle preconnection before sending the navigation.
                    scope.spawn(move || Self::respond(client, html, received));
                }
            });
        });
        Ok(Self {
            root,
            origin,
            posts,
            shutdown,
            server: Some(server),
        })
    }

    fn respond(
        mut client: std::net::TcpStream,
        html: &str,
        received: &std::sync::atomic::AtomicUsize,
    ) -> io::Result<()> {
        client.set_nonblocking(false)?;
        client.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut reader = BufReader::new(&client);
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 {
            return Ok(());
        }
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 {
                return Ok(());
            }
            if line == "\r\n" {
                break;
            }
        }
        if header.starts_with("GET /asb/sample=s0 ") {
            let mut png = io::Cursor::new(Vec::new());
            image::RgbImage::new(32, 18)
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            let bytes = png.into_inner();
            write!(
                client,
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )?;
            return client.write_all(&bytes);
        }
        if header.starts_with("POST /ping ") {
            let count = received.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let status = if count == 0 {
                "200 OK"
            } else {
                "403 Forbidden"
            };
            let body = r#"[["wrb.fr","iFxMud","[\"PUBLIC_ERROR_UNUSUAL_ACTIVITY\"]"]]"#;
            return write!(
                client,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
        let body = if header.starts_with("GET /project/") {
            html
        } else {
            "ok"
        };
        write!(
            client,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
    }

    fn launch(&self, id: Uuid, mode: Mode) -> Result<Browser> {
        let mut browser = Browser::launch(
            Some(id),
            mode,
            self.root.join("profile"),
            fs::File::create(self.root.join("lock"))?,
            &format!("{}/project/{id}", self.origin),
        )?;
        browser.ready(&self.origin)?;
        Ok(browser)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.shutdown.send(());
        if let Some(server) = self.server.take() {
            let _ = server.join();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub(crate) fn serve_test_page(html: String, id: Uuid, mode: Mode) -> Result<(Browser, String)> {
    let fixture = Fixture::new(html)?;
    let mut browser = fixture.launch(id, mode)?;
    let origin = fixture.origin.clone();
    browser.fixture = Some(fixture);
    Ok((browser, origin))
}

#[test]
#[ignore = "runs real Chrome in a loopback-only network namespace"]
fn cold_app_storage_and_delivery() -> Result<()> {
    use std::{sync::atomic::Ordering, time::Instant};
    let fixture = Fixture::new(r#"<button class="settings-trigger-button">Ready</button>"#.into())?;
    let origin = &fixture.origin;
    let id = Uuid::new_v4();
    for n in 0..2 {
        let start = Instant::now();
        #[cfg(target_os = "linux")]
        let mode = Mode::configured()?;
        #[cfg(not(target_os = "linux"))]
        let mode = Mode::Headless;
        let mut b = fixture.launch(id, mode)?;
        let ready = start.elapsed().as_micros();
        assert_eq!(
            b.eval("localStorage.getItem('trial')")?,
            if n == 0 { Value::Null } else { json!("kept") }
        );
        b.eval("localStorage.setItem('trial','kept')")?;
        b.call("Network.enable", json!({}))?;
        let mut allowed = true;
        b.guard_requests(move |request| {
            std::mem::take(&mut allowed) && request["method"] == "POST"
        });
        b.call(
            "Fetch.enable",
            json!({"patterns":[{"urlPattern":format!("{origin}/ping"),"requestStage":"Request"}]}),
        )?;
        let now = Instant::now();
        b.eval("setTimeout(()=>fetch('/ping',{method:'POST'}),15);true")?;
        b.await_reply(Duration::from_secs(2))?;
        ensure!(b.responses.len() == 1, "missing notification");
        let ms = now.elapsed().as_millis();
        assert_eq!(b.responses[0].status, if n == 0 { 200 } else { 403 });
        let warning = b.check_before_submit(false).unwrap_err();
        assert!(security_stop(&warning.to_string()), "{warning}");
        b.call("Page.enable", json!({}))?;
        b.call(
            "Page.setInterceptFileChooserDialog",
            json!({"enabled":true}),
        )?;
        b.call("Runtime.evaluate", json!({"expression":"const input=document.createElement('input'); input.type='file'; document.body.append(input);setTimeout(()=>input.click(),20)", "userGesture":true}))?;
        b.await_chooser()?;
        assert!(b.chooser.is_some());
        let blocked = b
            .eval("fetch('/ping',{method:'POST'}).then(()=>true)")
            .unwrap_err();
        assert!(blocked.to_string().contains("credit_guard"));
        println!("cold {n} ready_us={ready} event_ms={ms}");
        drop(b);
        assert_eq!(fixture.posts.load(Ordering::SeqCst), n + 1);
        assert!(!fixture.root.join("profile/SingletonLock").is_symlink());
    }
    Ok(())
}

#[test]
#[ignore = "runs real Chrome in a loopback-only network namespace"]
fn command_deadline_includes_unrelated_browser_events() -> Result<()> {
    let (mut b, _) = serve_test_page(
        r#"<button class="settings-trigger-button">Ready</button>"#.into(),
        Uuid::new_v4(),
        Mode::Headless,
    )?;
    let project = b.project.unwrap();
    b.eval("document.body.insertAdjacentHTML('beforeend','<flow-image-tile><img width=32 height=32 data-media-id=old></flow-image-tile>');true")?;
    let baseline = b.action("grid", &json!({"project":project,"baseline":true}))?;
    assert_eq!(baseline["tiles"][0][0], "old");
    let start_bytes = b.sent_bytes;
    for _ in 0..19 {
        b.action("grid", &json!({"project":project}))?;
    }
    let full = b.sent_bytes - start_bytes;
    let start_bytes = b.sent_bytes;
    let grid = b.watch_grid(project, false)?;
    for _ in 0..19 {
        b.read_grid(&grid)?;
    }
    let compact = b.sent_bytes - start_bytes;
    eprintln!("19 grid reads, local CDP request bytes {full} -> {compact}");
    assert!(compact * 10 < full);
    assert_eq!(b.read_grid(&grid)?["tiles"], json!([]));
    b.eval("document.querySelector('img').dataset.mediaId='new'")?;
    assert_eq!(b.read_grid(&grid)?["tiles"][0][0], "new");
    assert_eq!(b.read_grid(&grid)?["pending"], 0);
    b.eval("document.body.appendChild(document.createElement('flow-pending-tile')).textContent='waiting'")?;
    assert_eq!(b.read_grid(&grid)?["pending"], 1);
    b.call("Runtime.enable", json!({}))?;
    let start = Instant::now();
    let expression =
        "new Promise(resolve=>{setInterval(()=>console.log('event'),2);setTimeout(resolve,3000)})";
    let result = b.call_until(
        "Runtime.evaluate",
        json!({"expression":expression,"awaitPromise":true}),
        start + Duration::from_millis(150),
    );
    let error = result.unwrap_err();
    ensure!(
        error.to_string().contains("deadline"),
        "unexpected failure {error}"
    );
    ensure!(
        start.elapsed() < Duration::from_secs(2),
        "events extended deadline"
    );
    Ok(())
}

#[test]
#[ignore = "runs real Chrome in a loopback-only network namespace"]
#[cfg(unix)]
fn split_event_can_finish_after_poll_interval() -> Result<()> {
    let (mut b, _) = serve_test_page(
        r#"<button class="settings-trigger-button">Ready</button>"#.into(),
        Uuid::new_v4(),
        Mode::Headless,
    )?;
    let (local, mut peer) = UnixStream::pair()?;
    let original = std::mem::replace(&mut b.socket, BufReader::new(local));
    let event = json!({"method":"Page.fileChooserOpened","sessionId":b.session,"params":{"backendNodeId":17}});
    peer.write_all(event.to_string().as_bytes())?;
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        peer.write_all(&[0])
    });
    let outcome = b.await_event(Duration::from_millis(25), |b| b.chooser.is_some());
    writer.join().unwrap()?;
    b.socket = original;
    outcome?;
    assert_eq!(b.chooser, Some(17));
    Ok(())
}

#[test]
#[ignore = "real Chrome on loopback only"]
fn retrieves_original_image_in_its_project() -> Result<()> {
    let (mut b, origin) = serve_test_page(
        r#"<button class="settings-trigger-button">Ready</button>"#.into(),
        Uuid::new_v4(),
        Mode::Headless,
    )?;
    let data = b.original_bytes(&format!("{origin}/asb/sample=s0"))?;
    let image = image::load_from_memory(&data)?;
    assert_eq!((image.width(), image.height()), (32, 18));
    b.eval("history.replaceState(null,'','/about'); true")?;
    assert!(
        b.original_bytes(&format!("{origin}/asb/sample=s0"))
            .is_err()
    );
    Ok(())
}

#[test]
#[ignore = "real Chrome on loopback only"]
fn trusted_clicks_and_hidden_bframe() -> Result<()> {
    let id = Uuid::new_v4();
    let html = r#"
        <div id="hiddenWrap" style="opacity:0;visibility:hidden;position:fixed;top:0;left:0">
          <iframe id="bf" src="https://example.invalid/recaptcha/api2/bframe" width="300" height="300"></iframe>
        </div>
        <button class="settings-trigger-button" onclick="panel.hidden=!panel.hidden">Settings</button>
        <div id="panel" class="cdk-overlay-pane" hidden>
          <div role="radiogroup">
            <button role="radio" aria-checked="true"><mat-icon>image</mat-icon></button>
            <button role="radio" aria-checked="false"><mat-icon>videocam</mat-icon></button>
          </div>
          <div role="radiogroup">
            <button role="radio" aria-checked="false" onclick="this.setAttribute('aria-checked','true')"><mat-icon>crop_square</mat-icon></button>
          </div>
          <div role="radiogroup">
            <button role="radio" aria-checked="true">x1</button>
          </div>
          <button>Studio<mat-icon>arrow_drop_down</mat-icon></button>
          <flow-credit-cost-label class="settings-credit-cost">0</flow-credit-cost-label>
        </div>
        <div id="draft" contenteditable="true" style="width:200px;height:40px"></div>
        <script>
          window.trustedClicks = 0;
          window.moves = 0;
          document.addEventListener('mousemove', e => { if (e.isTrusted) window.moves++; });
          document.addEventListener('click', e => { if (e.isTrusted) window.trustedClicks++; });
        </script>
    "#;
    let (mut b, _) = serve_test_page(html.into(), id, Mode::Headless)?;
    assert_eq!(b.eval("Boolean(navigator.webdriver)")?, false);
    assert!(!b.has_visible_challenge()?);
    let check = b.action(
        "settings",
        &json!({"project":id,"mode":"image","model":"Studio","aspect":"1:1","count":1}),
    )?;
    assert_eq!(check["credits"], 0);
    assert!(b.eval("window.trustedClicks")?.as_u64().unwrap_or(0) >= 2);
    assert!(b.eval("window.moves")?.as_u64().unwrap_or(0) >= 6);
    b.action("closed", &json!({"project":id}))?;
    b.eval("hiddenWrap.style.opacity='1';hiddenWrap.style.visibility='visible';true")?;
    assert!(b.has_visible_challenge()?);
    let err = b.action("focus", &json!({"project":id})).unwrap_err();
    assert!(err.to_string().contains("security challenge"), "{err}");
    Ok(())
}

#[test]
#[ignore = "real Chrome on loopback only"]
fn agent_mode_cookie_bar_and_walkthrough_clear_before_settings() -> Result<()> {
    let id = Uuid::new_v4();
    let html = r#"<meta charset="utf-8">
        <style>
          .walkthrough-overlay{position:fixed;inset:0;z-index:20}
          .walkthrough-click-shield{position:fixed;inset:0;z-index:20;background:rgba(0,0,0,.3)}
          .walkthrough-dialog{position:fixed;top:40px;left:40px;z-index:21;background:#fff;padding:12px}
          .glue-cookie-notification-bar{position:fixed;left:0;right:0;bottom:0;height:80px;z-index:10;background:#eee}
          flow-prompt-box{position:fixed;left:40px;bottom:12px;z-index:5;display:flex;gap:8px}
        </style>
        <div class="walkthrough-overlay" id="wt">
          <div class="walkthrough-click-shield" aria-hidden="true"></div>
          <flow-agent-centric-walkthrough>
            <div role="dialog" aria-modal="true" class="walkthrough-dialog">
              <div class="walkthrough-actions">
                <button class="walkthrough-action-button" onclick="window.wtNext=true">Next</button>
                <button class="walkthrough-action-button" onclick="window.wtSkip=true;wt.remove()">Skip</button>
              </div>
            </div>
          </flow-agent-centric-walkthrough>
        </div>
        <div class="glue-cookie-notification-bar" id="cookieBar">
          <button class="glue-cookie-notification-bar__reject" onclick="window.cookieReject=true;cookieBar.remove()">Reject</button>
          <button class="glue-cookie-notification-bar__accept" onclick="window.cookieAccept=true;cookieBar.remove()">Accept</button>
        </div>
        <button class="mat-mdc-menu-trigger"><mat-icon>add</mat-icon></button>
        <flow-prompt-box id="composer">
          <flow-creative-agent-prompt-box id="agentBox">
            <div contenteditable="true" style="width:160px;height:28px"></div>
            <flow-agent-mode-switch>
              <button type="button" class="switch checked" aria-pressed="true" aria-label="Flow Agent"
                onclick="toggleAgent()"><mat-icon>spark</mat-icon></button>
            </flow-agent-mode-switch>
          </flow-creative-agent-prompt-box>
          <div id="directBox" hidden>
            <button class="add-menu-trigger"><mat-icon>add</mat-icon></button>
            <div contenteditable="true" style="width:160px;height:28px"></div>
            <button class="settings-trigger-button" aria-label="Settings trigger" onclick="panel.hidden=!panel.hidden">Image</button>
            <flow-agent-mode-switch>
              <button type="button" class="switch" aria-pressed="false" aria-label="Flow Agent"
                onclick="toggleAgent()"><mat-icon>spark_off</mat-icon></button>
            </flow-agent-mode-switch>
            <flow-generate-icon-button><button disabled><mat-icon>arrow_forward</mat-icon></button></flow-generate-icon-button>
          </div>
        </flow-prompt-box>
        <div id="panel" class="cdk-overlay-pane" hidden>
          <div role="radiogroup">
            <button role="radio" aria-checked="true"><mat-icon>image</mat-icon></button>
            <button role="radio" aria-checked="false"><mat-icon>videocam</mat-icon></button>
          </div>
          <button aria-label="Select model family" onclick="menu.hidden=false">🍌 Nano Banana 3<mat-icon>arrow_drop_down</mat-icon></button>
          <flow-credit-cost-label class="settings-credit-cost">Generating will use 0 credits</flow-credit-cost-label>
        </div>
        <div id="menu" class="cdk-overlay-pane" hidden>
          <button role="menuitem">🍌 Nano Banana 3</button>
        </div>
        <script>
          window.toggleAgent = () => { agentBox.hidden = true; directBox.hidden = false; };
        </script>
    "#;
    let (mut b, _) = serve_test_page(html.into(), id, Mode::Headless)?;
    let models = b.action(
        "models",
        &json!({"project":id,"mode":"image","model":"Nano Banana 3"}),
    )?;
    assert_eq!(models["models"], json!(["🍌 Nano Banana 3"]));
    assert_eq!(b.eval("Boolean(window.wtSkip)")?, true);
    assert_eq!(b.eval("Boolean(window.wtNext)")?, false);
    assert_eq!(b.eval("Boolean(window.cookieReject)")?, true);
    assert_eq!(b.eval("Boolean(window.cookieAccept)")?, false);
    b.eval("menu.hidden=true;document.body.insertAdjacentHTML('beforeend','<div id=\"bd\" class=\"cdk-overlay-backdrop settings-menu-backdrop\" style=\"position:fixed;inset:0;z-index:15\" onclick=\"panel.hidden=true;bd.remove()\"></div>');true")?;
    b.action("closed", &json!({"project":id}))?;
    assert_eq!(b.eval("panel.hidden")?, true);

    b.eval("document.body.insertAdjacentHTML('beforeend','<flow-loading-page id=\"splash\" style=\"position:fixed;inset:0;z-index:25\"></flow-loading-page>');setTimeout(()=>splash.remove(),120);true")?;
    let ok = b.action("doctor", &json!({"project":id}))?;
    assert_eq!(ok["ready"], true, "{ok}");

    b.eval(r#"
      panel.insertAdjacentHTML('beforeend',
        '<button class="aspect-ratio-menu-trigger" onclick="amenu.hidden=false;abd.hidden=false">1:1<mat-icon>arrow_drop_down</mat-icon></button>' +
        '<div role="radiogroup"><button role="radio" aria-checked="true" onclick="this.setAttribute(\'aria-checked\',\'true\');x4.setAttribute(\'aria-checked\',\'false\')">x1</button>' +
        '<button id="x4" role="radio" aria-checked="false" onclick="this.setAttribute(\'aria-checked\',\'true\')">x4</button></div>'
      );
      document.body.insertAdjacentHTML('beforeend',
        '<div id="abd" class="cdk-overlay-backdrop settings-menu-backdrop" style="position:fixed;inset:0;z-index:25" hidden></div>' +
        '<div id="amenu" class="cdk-overlay-pane" style="position:fixed;top:40px;left:40px;z-index:26" hidden>' +
        '<button role="menuitemradio" onclick="document.querySelector(\'.aspect-ratio-menu-trigger\').firstChild.textContent=\'16:9\';setTimeout(()=>{amenu.hidden=true;abd.hidden=true},140)">16:9 Widescreen</button></div>'
      );
      true
    "#)?;
    let checked = b.action(
        "settings",
        &json!({"project":id,"mode":"image","model":"Nano Banana 3","aspect":"16:9","count":4}),
    )?;
    assert_eq!(checked["credits"], 0);
    assert_eq!(b.eval("x4.getAttribute('aria-checked')")?, "true");
    b.eval("panel.hidden=true;true")?;

    b.eval(
        "document.body.insertAdjacentHTML('beforeend','<div id=\"cover\" class=\"cdk-overlay-backdrop\" style=\"position:fixed;inset:0;z-index:30\"></div>');true",
    )?;
    let occluded = b.action("doctor", &json!({"project":id}))?;
    assert_eq!(occluded["ready"], false, "{occluded}");
    assert_eq!(occluded["controls"]["settings"], false, "{occluded}");
    assert_eq!(occluded["dom"]["block"][0], "occluded", "{occluded}");

    b.eval(
        "cover.remove();document.body.insertAdjacentHTML('beforeend','<app-onboarding-dialog role=\"dialog\">Terms</app-onboarding-dialog>');true",
    )?;
    let err = b
        .action("doctor", &json!({"project":id}))
        .unwrap_err()
        .to_string();
    assert!(err.contains("confirmation required"), "{err}");
    Ok(())
}
