use super::*;
#[cfg(unix)]
use std::os::unix::{io::AsRawFd, net::UnixStream, process::CommandExt};
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::Transport;
#[cfg(unix)]
type Transport = BufReader<UnixStream>;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub(crate) const VISIBLE_CHALLENGE_JS: &str = r#"[...document.querySelectorAll('iframe[src*="recaptcha/api2/bframe"]')].some(e=>{const r=e.getBoundingClientRect();if(r.width<=10||r.height<=10)return false;for(let p=e;p;p=p.parentElement){const s=getComputedStyle(p);if(s.visibility==='hidden'||s.display==='none'||s.opacity==='0')return false}return true})"#;

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Headed,
    Headless,
}

impl Mode {
    pub fn configured() -> Result<Self> {
        match std::env::var("GFLOW_RS_BROWSER").as_deref() {
            Ok("headed") => Ok(Self::Headed),
            Err(std::env::VarError::NotPresent) => Ok(if cfg!(target_os = "linux") {
                Self::Headed
            } else {
                Self::Headless
            }),
            Ok("headless") => Ok(Self::Headless),
            _ => bail!("GFLOW_RS_BROWSER must be headed or headless"),
        }
    }
}

pub(crate) fn chrome(dir: &std::path::Path, private_display: bool) -> Result<Command> {
    let binary = platform::browser()
        .context("Chrome not found, set GFLOW_RS_CHROME to an absolute executable path")?;
    let mut cmd = if cfg!(target_os = "linux") && private_display {
        let mut wrapper = Command::new("/usr/bin/xvfb-run");
        wrapper
            .args(["-a", "-s", "-screen 0 1440x1080x24 -nolisten tcp"])
            .arg(&binary)
            .arg("--ozone-platform=x11");
        wrapper
    } else {
        Command::new(binary)
    };
    #[cfg(test)]
    if dir.starts_with(std::env::temp_dir()) {
        cmd.args([
            "--disable-background-networking",
            "--use-mock-keychain",
            "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
            "--disable-component-update",
        ]);
    }
    cmd.args([
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-blink-features=AutomationControlled",
    ]);
    #[cfg(target_os = "linux")]
    cmd.arg("--disable-dev-shm-usage");
    cmd.arg(format!("--user-data-dir={}", dir.display()))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(cmd)
}

pub struct Reply {
    pub id: String,
    pub status: u16,
    pub rpc: Option<String>,
    pub matched: bool,
}

fn batch(url: &str) -> bool {
    #[cfg(test)]
    if url.starts_with("http://127.0.0.1:") && url.ends_with("/ping") {
        return true;
    }
    url.starts_with("https://flow.google.com/")
        && url
            .split('?')
            .next()
            .is_some_and(|path| path.ends_with("/batchexecute"))
}

fn submit_count(url: &str) -> usize {
    url.split_once('?')
        .into_iter()
        .flat_map(|(_, query)| form_urlencoded::parse(query.as_bytes()))
        .filter(|(k, _)| k == "rpcids")
        .map(|(_, ids)| {
            ids.split(',')
                .filter(|id| diagnostics::operation(id).is_some_and(|op| op.ends_with("_submit")))
                .count()
        })
        .sum()
}

fn request_rpc(url: &str) -> Option<&str> {
    let mut ids = url
        .split_once('?')?
        .1
        .split('&')
        .filter_map(|part| part.strip_prefix("rpcids="));
    let id = ids.next()?;
    if ids.next().is_some() {
        return None;
    }
    let mut known = id
        .split(',')
        .flat_map(|part| part.split("%2C"))
        .flat_map(|part| part.split("%2c"))
        .filter(|id| diagnostics::operation(id).is_some());
    let first = known.next()?;
    let mut submits = std::iter::once(first)
        .chain(known)
        .filter(|id| diagnostics::operation(id).is_some_and(|op| op.ends_with("_submit")));
    let chosen = submits.next().unwrap_or(first);
    submits.next().is_none().then_some(chosen)
}

fn tracked_submit(request: &Value, project: Option<Uuid>) -> Option<&str> {
    let url = request["url"].as_str()?;
    let id = request_rpc(url)?;
    if !diagnostics::operation(id)?.ends_with("_submit") {
        return None;
    }
    let body = request["postData"].as_str()?;
    let project = project?.to_string();
    let mut values = form_urlencoded::parse(body.as_bytes()).filter(|(k, _)| k == "f.req");
    if let Some((_, raw)) = values.next() {
        if values.next().is_some() {
            return None;
        }
        let groups: Value = serde_json::from_str(&raw).ok()?;
        let mut submits = groups
            .as_array()?
            .iter()
            .filter_map(Value::as_array)
            .flatten()
            .filter(|v| {
                v[0].as_str()
                    .and_then(diagnostics::operation)
                    .is_some_and(|op| op.ends_with("_submit"))
            });
        let item = submits.next()?;
        if item[0] != id || submits.next().is_some() {
            return None;
        }
        let payload: Value = serde_json::from_str(item[1].as_str()?).ok()?;
        fn contains(v: &Value, project: &str) -> bool {
            match v {
                Value::Array(a) => a.iter().any(|v| contains(v, project)),
                Value::Object(o) => o.values().any(|v| contains(v, project)),
                _ => v == project,
            }
        }
        return contains(&payload, &project).then_some(id);
    }
    (body == project && !url.contains(',') && !url.to_ascii_lowercase().contains("%2c"))
        .then_some(id)
}

fn remaining(deadline: Instant) -> Result<Duration> {
    let time = deadline.saturating_duration_since(Instant::now());
    ensure!(!time.is_zero(), "browser command deadline exceeded");
    Ok(time)
}

#[cfg(unix)]
fn transport_error(error: io::Error) -> io::Error {
    match error.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
            io::Error::new(io::ErrorKind::TimedOut, "browser command deadline exceeded")
        }
        _ => error,
    }
}

type RequestGuard = Box<dyn FnMut(&Value) -> bool + Send>;

struct ImageRequest {
    url: String,
    id: Option<String>,
}

pub struct Browser {
    #[cfg(test)]
    fixture: Option<tests::Fixture>,
    request_guard: Option<RequestGuard>,
    pub project: Option<Uuid>,
    pub mode: Mode,
    process: Child,
    socket: Transport,
    session: Value,
    seq: u64,
    #[cfg(test)]
    sent_bytes: usize,
    image: Option<ImageRequest>,
    pending: std::collections::HashMap<String, Reply>,
    pub submit_requests: usize,
    pub responses: Vec<Reply>,
    pub chooser: Option<u64>,
    rng: u64,
    cursor: (f64, f64),
    _lock: fs::File,
}
impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.send(
            &json!({"id":0,"method":"Browser.close"}),
            Instant::now() + Duration::from_millis(100),
        );
        for _ in 0..50 {
            if matches!(self.process.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        // The private process group also owns Xvfb when the wrapper is stuck.
        #[cfg(windows)]
        let _ = self.process.kill();
        #[cfg(unix)]
        unsafe {
            libc::killpg(self.process.id() as i32, libc::SIGKILL);
        }
        let _ = self.process.wait();
    }
}
impl Browser {
    pub(crate) fn launch(
        project: Option<Uuid>,
        mode: Mode,
        dir: PathBuf,
        lock: fs::File,
        destination: &str,
    ) -> Result<Self> {
        let mut cmd = chrome(&dir, mode == Mode::Headed)?;
        if mode == Mode::Headless {
            cmd.arg("--headless");
        }
        cmd.arg(destination);
        let mut b = Self::spawn(cmd, project, mode, lock)?;
        let targets = b.call("Target.getTargets", json!({})).context(match mode {
            Mode::Headed => "cannot start headed browser, check display",
            Mode::Headless => "cannot start headless Chrome",
        })?;
        let mut pages = targets["targetInfos"]
            .as_array()
            .context("no targets")?
            .iter()
            .filter(|t| t["type"] == "page");
        let page = pages.next().context("no browser page")?;
        ensure!(pages.next().is_none(), "unexpected extra browser page");
        b.attach_page(&page["targetId"])?;
        Ok(b)
    }
    fn attach_page(&mut self, id: &Value) -> Result<()> {
        self.session = self.call(
            "Target.attachToTarget",
            json!({"targetId":id,"flatten":true}),
        )?["sessionId"]
            .clone();
        ensure!(self.session.is_string(), "missing browser session");
        self.call(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({"source":"if(navigator.webdriver)Object.defineProperty(Navigator.prototype,'webdriver',{get:()=>false})"}),
        )?;
        if self.mode == Mode::Headless {
            self.call(
                "Emulation.setDeviceMetricsOverride",
                json!({"width":1440,"height":900,"deviceScaleFactor":1,"mobile":false,"screenWidth":1440,"screenHeight":1080}),
            )?;
        }
        Ok(())
    }
    fn spawn(mut cmd: Command, project: Option<Uuid>, mode: Mode, lock: fs::File) -> Result<Self> {
        #[cfg(all(test, not(target_os = "linux")))]
        ensure!(
            mode == Mode::Headless && cmd.get_args().any(|arg| arg == "--headless"),
            "desktop tests require headless Chrome"
        );
        cmd.args(["--remote-debugging-pipe", "--window-size=1440,1080"])
            .stdin(Stdio::null());
        #[cfg(unix)]
        let (process, socket) = {
            let (local, remote) = UnixStream::pair()?;
            let fd = remote.as_raw_fd();
            cmd.process_group(0);
            // Chrome reads DevTools messages from fd 3 and writes replies to fd 4.
            unsafe {
                cmd.pre_exec(move || {
                    for dest in [3, 4] {
                        if libc::dup2(fd, dest) < 0 || libc::fcntl(dest, libc::F_SETFD, 0) < 0 {
                            return Err(io::Error::last_os_error());
                        }
                    }
                    Ok(())
                });
            }
            (
                cmd.spawn().context("browser launch failed")?,
                BufReader::new(local),
            )
        };
        #[cfg(windows)]
        let (process, socket) = Transport::spawn(cmd)?;
        let seed = Uuid::new_v4().as_u128();
        let rng = ((seed as u64) ^ ((seed >> 64) as u64)).max(1);
        let mut browser = Self {
            #[cfg(test)]
            fixture: None,
            request_guard: None,
            project,
            mode,
            process,
            socket,
            session: Value::Null,
            seq: 0,
            #[cfg(test)]
            sent_bytes: 0,
            image: None,
            pending: Default::default(),
            submit_requests: 0,
            responses: vec![],
            chooser: None,
            rng,
            cursor: (0.0, 0.0),
            _lock: lock,
        };
        browser.cursor = (
            browser.rand_range(420, 980) as f64,
            browser.rand_range(340, 720) as f64,
        );
        Ok(browser)
    }
    pub fn open(project: Option<Uuid>, mode: Mode) -> Result<Self> {
        let (dir, lock) = profile()?;
        let url = project.map_or_else(
            || "https://flow.google.com/".into(),
            |id| format!("https://flow.google.com/project/{id}"),
        );
        let mut b = Self::launch(project, mode, dir, lock, &url)?;
        b.ready("https://flow.google.com")?;
        Ok(b)
    }
    pub fn credits(mode: Mode) -> Result<Self> {
        let (dir, lock) = profile()?;
        let mut browser = Self::launch(None, mode, dir, lock, "about:blank")?;
        browser.call("Network.enable", json!({}))?;
        let navigation =
            browser.call("Page.navigate", json!({"url":"https://flow.google.com/"}))?;
        ensure!(navigation["errorText"].is_null(), "Flow navigation failed");
        browser.ready("https://flow.google.com")?;
        Ok(browser)
    }
    pub(crate) fn ready(&mut self, expected: &str) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            let response = self.call_until(
                "Runtime.evaluate",
                json!({"expression":include_str!("ready.js"),"returnByValue":true,"awaitPromise":true,"timeout":4000}),
                deadline,
            )?;
            if response.is_null() {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            ensure!(
                response["exceptionDetails"].is_null(),
                "page readiness check failed"
            );
            let state = &response["result"]["value"];
            ensure!(
                state["navigation_error"] != true,
                "Chrome could not load the requested page"
            );
            if state["origin"] == "https://accounts.google.com"
                || (state["origin"] == expected && state["path"] == "/about")
            {
                bail!("owner login required")
            }
            ensure!(state["challenge"] != true, "security challenge");
            if self.project.is_some()
                && state["origin"] == expected
                && state["missing"] == true
                && state["ready"] != true
            {
                return Err(project::Missing.into());
            }
            if state["origin"] == expected && state["ready"] == true {
                if let Some(id) = self.project {
                    ensure!(state["path"] == format!("/project/{id}"), "wrong project")
                }
                return Ok(());
            }
        }
        bail!("Flow unavailable or signed out")
    }
    pub fn check_before_submit(&mut self, video: bool) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            ensure!(
                !self.pending.values().any(|r| r.status == 403),
                "security challenge, inspect Flow"
            );
            ensure!(self.submit_requests == 0, "unexpected early submission");
            if self.responses.is_empty() {
                return Ok(());
            }
            for reply in std::mem::take(&mut self.responses) {
                ensure!(reply.status != 403, "security challenge, inspect Flow");
                if reply.status == 0 {
                    continue;
                }
                let body = self.call_until(
                    "Network.getResponseBody",
                    json!({"requestId":reply.id}),
                    deadline,
                )?;
                let text = body["body"]
                    .as_str()
                    .filter(|_| body["base64Encoded"] != true)
                    .context("unreadable pre-submit response")?;
                match diagnostics::inspect(text, reply.status, None, video, false, &mut Value::Null)
                {
                    Err(error) if security_stop(&error.to_string()) => return Err(error),
                    Ok(rows) => ensure!(
                        !rows.iter().any(diagnostics::is_submit),
                        "unexpected early submission"
                    ),
                    _ => {}
                }
            }
        }
    }

    pub fn begin_capture(&mut self) {
        self.submit_requests = 0;
        self.pending.clear();
        self.responses.clear();
    }
    pub fn guard_requests(&mut self, guard: impl FnMut(&Value) -> bool + Send + 'static) {
        self.request_guard = Some(Box::new(guard));
    }
    fn send(&mut self, request: &Value, deadline: Instant) -> Result<()> {
        let mut bytes = serde_json::to_vec(request)?;
        bytes.push(0);
        #[cfg(test)]
        {
            self.sent_bytes += bytes.len();
        }
        #[cfg(windows)]
        {
            self.socket.write(bytes, deadline)
        }
        #[cfg(unix)]
        {
            let socket = self.socket.get_mut();
            let mut rest = bytes.as_slice();
            while !rest.is_empty() {
                socket.set_write_timeout(Some(remaining(deadline)?))?;
                let n = socket.write(rest).map_err(transport_error)?;
                ensure!(n > 0, "browser disconnected");
                rest = &rest[n..];
            }
            Ok(())
        }
    }
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.call_until(method, params, Instant::now() + Duration::from_secs(60))
    }
    fn call_until(&mut self, method: &str, params: Value, deadline: Instant) -> Result<Value> {
        self.seq += 1;
        let mut request = json!({"id":self.seq,"method":method,"params":params});
        if !self.session.is_null() {
            request["sessionId"] = self.session.clone()
        }
        self.send(&request, deadline)?;
        loop {
            let mut msg = self.receive(deadline)?;
            if msg["id"] == self.seq {
                let error = &msg["error"];
                if !error.is_null() {
                    let navigating = error["message"].as_str().is_some_and(|s| {
                        [
                            "Execution context was destroyed",
                            "Cannot find context",
                            "Cannot find default execution context",
                            "Inspected target navigated or closed",
                            "Promise was collected",
                        ]
                        .iter()
                        .any(|m| s.contains(m))
                    });
                    if (method == "Runtime.evaluate"
                        && navigating
                        && request["params"]["expression"] == include_str!("ready.js"))
                        || (method == "Network.getResponseBody" && error["code"] == -32000)
                    {
                        return Ok(Value::Null);
                    }
                    let code = error["code"].as_i64().unwrap_or_default();
                    let kind = if navigating {
                        "context changed"
                    } else {
                        "command rejected"
                    };
                    bail!("browser command failed: {method} ({kind}, CDP {code})")
                }
                return Ok(msg["result"].take());
            }
        }
    }
    fn receive(&mut self, deadline: Instant) -> Result<Value> {
        #[cfg(windows)]
        let bytes = self.socket.read(deadline)?;
        #[cfg(unix)]
        let bytes = {
            let mut bytes = Vec::new();
            loop {
                let time = remaining(deadline)?;
                if self.socket.buffer().is_empty() {
                    self.socket.get_ref().set_read_timeout(Some(time))?;
                }
                let buf = self.socket.fill_buf().map_err(transport_error)?;
                ensure!(!buf.is_empty(), "browser disconnected");
                let end = buf.iter().position(|&b| b == 0);
                let len = end.unwrap_or(buf.len());
                ensure!(bytes.len() + len < 32 << 20, "browser message too large");
                bytes.extend_from_slice(&buf[..len]);
                self.socket.consume(len + usize::from(end.is_some()));
                if end.is_some() {
                    break;
                }
            }
            bytes
        };
        let msg: Value = serde_json::from_slice(&bytes)?;
        if msg["id"] == -1 {
            ensure!(
                msg["error"].is_null(),
                "credit_guard: request interception failed"
            );
        }
        if msg["method"] == "Fetch.requestPaused" && msg["sessionId"] == self.session {
            let params = &msg["params"];
            let id = params["requestId"]
                .as_str()
                .context("missing intercepted request id")?;
            let allowed = self
                .request_guard
                .as_mut()
                .is_some_and(|guard| guard(&params["request"]));
            let (method, params) = if allowed {
                ("Fetch.continueRequest", json!({"requestId":id}))
            } else {
                (
                    "Fetch.failRequest",
                    json!({"requestId":id,"errorReason":"BlockedByClient"}),
                )
            };
            self.send(
                &json!({"id":-1,"method":method,"params":params,"sessionId":self.session}),
                deadline,
            )?;
            ensure!(allowed, "credit_guard: blocked request, check job status");
        }
        if msg["method"] == "Page.fileChooserOpened" && msg["sessionId"] == self.session {
            self.chooser = msg["params"]["backendNodeId"].as_u64();
        }
        if msg["sessionId"] == self.session
            && let Some(id) = msg["params"]["requestId"].as_str()
        {
            let params = &msg["params"];
            if let Some(image) = &mut self.image
                && msg["method"] == "Network.requestWillBeSent"
                && params["request"]["url"] == image.url
                && params["type"] == "Image"
            {
                ensure!(
                    image.id.as_deref().is_none_or(|old| old == id),
                    "ambiguous image request"
                );
                image.id = Some(id.to_owned());
            }
            match msg["method"].as_str() {
                Some("Network.requestWillBeSent") if params["request"]["method"] == "POST" => {
                    if let Some(url) = params["request"]["url"].as_str().filter(|url| batch(url)) {
                        let rpc = request_rpc(url);
                        self.submit_requests += submit_count(url);
                        self.pending.insert(
                            id.into(),
                            Reply {
                                id: id.into(),
                                rpc: rpc.map(str::to_owned),
                                matched: tracked_submit(&params["request"], self.project).is_some(),
                                status: 0,
                            },
                        );
                    }
                }
                Some("Network.responseReceived") => {
                    if let Some(reply) = self.pending.get_mut(id)
                        && params["response"]["url"].as_str().is_some_and(batch)
                    {
                        reply.status =
                            params["response"]["status"].as_f64().unwrap_or_default() as u16;
                    }
                }
                Some("Network.loadingFinished" | "Network.loadingFailed") => {
                    if let Some(reply) = self.pending.remove(id)
                        && (reply.status != 0 || reply.rpc.is_some())
                    {
                        self.responses.push(reply)
                    }
                }
                _ => {}
            }
        }
        Ok(msg)
    }
    pub fn original_bytes(&mut self, url: &str) -> Result<Vec<u8>> {
        use base64::Engine;
        let project = self.project.context("missing image project")?;
        self.action("grid", &json!({"project":project}))?;
        self.call(
            "Network.enable",
            json!({"maxResourceBufferSize":24<<20,"maxTotalBufferSize":32<<20}),
        )?;
        self.image = Some(ImageRequest {
            url: url.to_owned(),
            id: None,
        });
        let loaded = self.eval(&format!(
            r#"(async()=>{{
            const img=new Image()
            img.src={}
            await img.decode()
            return img.naturalWidth>0
        }})()"#,
            json!(url)
        ));
        let image = self.image.take().context("missing image request")?;
        ensure!(loaded? == true, "image did not load");
        let id = image.id.context("unconfirmed image request")?;
        let body = self.call("Network.getResponseBody", json!({"requestId":id}))?;
        ensure!(
            body["base64Encoded"] == true,
            "missing original image bytes"
        );
        Ok(base64::engine::general_purpose::STANDARD
            .decode(body["body"].as_str().context("missing image body")?)?)
    }
    pub fn await_reply(&mut self, timeout: Duration) -> Result<()> {
        self.await_event(timeout, |b| !b.responses.is_empty())
    }
    pub fn await_chooser(&mut self) -> Result<()> {
        self.await_event(Duration::from_secs(3), |b| b.chooser.is_some())
    }
    fn await_event(&mut self, timeout: Duration, ready: impl Fn(&Self) -> bool) -> Result<()> {
        let start = std::time::Instant::now();
        while !ready(self) && start.elapsed() < timeout {
            #[cfg(windows)]
            if !self.socket.ready(timeout.saturating_sub(start.elapsed()))? {
                break;
            }
            #[cfg(unix)]
            if self.socket.buffer().is_empty() {
                let mut fd = libc::pollfd {
                    fd: self.socket.get_ref().as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                let remaining = timeout.saturating_sub(start.elapsed()).as_millis() as i32;
                match unsafe { libc::poll(&mut fd, 1, remaining) } {
                    0 => break,
                    -1 => {
                        let e = io::Error::last_os_error();
                        if e.kind() == io::ErrorKind::Interrupted {
                            continue;
                        }
                        return Err(e.into());
                    }
                    _ => {}
                }
            }
            // A readable pipe may contain only the first fragment of a CDP message.
            self.receive(Instant::now() + Duration::from_secs(8))?;
        }
        Ok(())
    }
    pub fn eval(&mut self, expr: &str) -> Result<Value> {
        self.evaluate(expr, false)
    }
    fn evaluate(&mut self, expr: &str, file_chooser: bool) -> Result<Value> {
        let mut r = self.call(
            "Runtime.evaluate",
            json!({"expression":expr,"returnByValue":true,"awaitPromise":true,"timeout":45000,"userGesture":file_chooser}),
        )?;
        ensure!(r["exceptionDetails"].is_null(), "browser operation failed");
        Ok(r["result"]["value"].take())
    }
    fn action_source(&self) -> String {
        let script = include_str!("flow.js");
        #[cfg(test)]
        let script = self.fixture.as_ref().map_or_else(
            || script.to_owned(),
            |f| script.replace("https://flow.google.com", &f.origin),
        );
        format!(
            "(op,data)=>({script})(op,data,{})",
            include_str!("credits.js")
        )
    }

    pub fn watch_grid(&mut self, project: Uuid, video: bool) -> Result<String> {
        let expr = format!(
            "()=>({})(\"grid\",{{project:{},poll:true,video:{video}}})",
            self.action_source(),
            json!(project)
        );
        let handle = self.call("Runtime.evaluate", json!({"expression":expr}))?;
        Ok(handle["result"]["objectId"]
            .as_str()
            .context("cannot observe result grid")?
            .to_owned())
    }

    pub fn read_grid(&mut self, handle: &str) -> Result<Value> {
        let mut reply=self.call("Runtime.callFunctionOn",json!({"objectId":handle,"functionDeclaration":"function(){return this()}","returnByValue":true,"awaitPromise":true}))?;
        ensure!(
            reply["exceptionDetails"].is_null() && reply["result"]["value"]["tiles"].is_array()
                || reply["result"]["value"]["error"].is_string(),
            "result grid unavailable"
        );
        Self::action_result(reply["result"]["value"].take())
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x.max(1);
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn rand_range(&mut self, min: u64, max: u64) -> u64 {
        if max <= min {
            return min;
        }
        min + (self.next_u64() % (max - min + 1))
    }

    fn rand_unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / ((1u64 << 53) as f64))
    }

    pub fn jitter(&mut self, min_ms: u64, max_ms: u64) {
        let ms = self.rand_range(min_ms, max_ms);
        if ms > 0 {
            std::thread::sleep(Duration::from_millis(ms));
        }
    }

    pub fn click_point(&mut self, x: f64, y: f64) -> Result<()> {
        let (sx, sy) = self.cursor;
        let steps = 3u32;
        for step in 1..=steps {
            let t = f64::from(step) / f64::from(steps);
            let wobble = if step < steps {
                (self.rand_unit() - 0.5) * 8.0
            } else {
                0.0
            };
            let mx = sx + (x - sx) * t + wobble;
            let my = sy + (y - sy) * t + wobble;
            self.call(
                "Input.dispatchMouseEvent",
                json!({"type":"mouseMoved","x":mx,"y":my}),
            )?;
            self.jitter(8, 18);
        }
        self.call(
            "Input.dispatchMouseEvent",
            json!({"type":"mousePressed","button":"left","buttons":1,"clickCount":1,"x":x,"y":y}),
        )?;
        self.jitter(25, 60);
        self.call(
            "Input.dispatchMouseEvent",
            json!({"type":"mouseReleased","button":"left","buttons":0,"clickCount":1,"x":x,"y":y}),
        )?;
        self.cursor = (x, y);
        Ok(())
    }

    pub fn click_box(&mut self, target: &Value) -> Result<()> {
        let x = target["x"].as_f64().context("missing click x")?;
        let y = target["y"].as_f64().context("missing click y")?;
        let dx = target["w"].as_f64().map_or(0.0, |w| {
            (self.rand_unit() * 2.0 - 1.0) * (w * 0.15).min(4.0)
        });
        let dy = target["h"].as_f64().map_or(0.0, |h| {
            (self.rand_unit() * 2.0 - 1.0) * (h * 0.15).min(4.0)
        });
        self.click_point(x + dx, y + dy)
    }

    pub fn set_slider(&mut self, steps: u64) -> Result<()> {
        for kind in ["keyDown", "keyUp"] {
            self.call(
                "Input.dispatchKeyEvent",
                json!({"type":kind,"key":"Home","code":"Home","windowsVirtualKeyCode":36}),
            )?;
        }
        self.jitter(20, 45);
        for _ in 0..steps {
            for kind in ["keyDown", "keyUp"] {
                self.call(
                    "Input.dispatchKeyEvent",
                    json!({"type":kind,"key":"ArrowRight","code":"ArrowRight","windowsVirtualKeyCode":39}),
                )?;
            }
            self.jitter(12, 28);
        }
        Ok(())
    }

    pub fn has_visible_challenge(&mut self) -> Result<bool> {
        Ok(self.eval(VISIBLE_CHALLENGE_JS)? == true)
    }

    pub fn action(&mut self, op: &str, data: &Value) -> Result<Value> {
        let mut payload = if data.is_null() {
            json!({})
        } else {
            data.clone()
        };
        let mut resumed = false;
        let mut prep_steps = 0u8;
        let mut prep_kind: Option<String> = None;
        for _ in 0..32 {
            if let Some(map) = payload.as_object_mut() {
                if resumed {
                    map.insert("_resumed".into(), json!(true));
                } else {
                    map.remove("_resumed");
                }
                if prep_steps > 0 {
                    map.insert("_prep".into(), json!(prep_steps));
                }
                if let Some(kind) = &prep_kind {
                    map.insert("_prep_kind".into(), json!(kind));
                } else {
                    map.remove("_prep_kind");
                }
            }
            let v = self.evaluate(
                &format!("({})({},{})", self.action_source(), json!(op), payload),
                op == "upload",
            )?;
            if v["click"].is_object() {
                self.click_box(&v["click"])?;
                if v["done"] == true {
                    return Ok(json!(true));
                }
                if let Some(kind) = v["prep"].as_str() {
                    prep_steps += 1;
                    ensure!(
                        prep_steps <= 8,
                        "Flow stopped: overlay or mode did not clear"
                    );
                    prep_kind = Some(kind.to_owned());
                    self.jitter(90, 170);
                } else {
                    prep_kind = None;
                    resumed = true;
                    self.jitter(45, 110);
                }
                continue;
            }
            if v["slider"].is_object() {
                let steps = v["slider"]["steps"]
                    .as_u64()
                    .context("missing slider steps")?;
                self.click_box(&v["slider"]["box"])?;
                self.jitter(30, 70);
                self.set_slider(steps)?;
                self.jitter(60, 130);
                prep_kind = None;
                resumed = true;
                continue;
            }
            return Self::action_result(v);
        }
        bail!("Flow stopped: control did not settle")
    }
    fn action_result(v: Value) -> Result<Value> {
        if let Some(error) = v["error"].as_str() {
            let diag = format_dom_diag(&v["dom"]);
            if diag.is_empty() {
                bail!("Flow stopped: {error}")
            }
            bail!("Flow stopped: {error} ({diag})")
        }
        Ok(v)
    }
}

pub(crate) fn format_dom_diag(dom: &Value) -> String {
    let list = |key: &str| -> Option<String> {
        let items: Vec<&str> = dom[key]
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| !s.is_empty() && s.len() <= 40)
            .take(12)
            .collect();
        (!items.is_empty()).then(|| format!("{key}: [{}]", items.join(", ")))
    };
    let parts: Vec<String> = ["tags", "icons", "roles", "block"]
        .into_iter()
        .filter_map(list)
        .collect();
    parts.join("; ")
}

pub(crate) fn profile() -> Result<(PathBuf, fs::File)> {
    let root = home()?;
    let lock = crate::platform::file()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("lock"))?;
    lock.try_lock()
        .context("Flow profile busy, finish login or wait for the current job")?;
    let dir = root.join("profile");
    ensure!(
        !dir.join("SingletonLock").is_symlink(),
        "profile open in another browser"
    );

    Ok((dir, lock))
}
mod login;
pub use login::{login, open_interactive};

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::serve_test_page;
