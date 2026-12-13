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
    for (suffix, body, expected) in [
        ("", project.to_string(), Some("ogiZ0b")),
        ("", String::new(), None),
        ("&rpcids=YhhmEf", project.to_string(), None),
        ("%2CiFxMud", project.to_string(), None),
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
            received.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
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
        let mut b = fixture.launch(id, Mode::configured()?)?;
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
        assert_eq!(b.responses[0].status, 200);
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
