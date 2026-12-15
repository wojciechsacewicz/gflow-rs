use super::*;
use std::io::IsTerminal;

fn verify() -> Result<Value> {
    let report = crate::run(&["doctor", "live"], Value::Null)?;
    ensure!(
        report["projects_page_ready"] == true,
        "Flow access not verified"
    );
    Ok(json!({"signed_in":true,"session_checked":true,"submitted":false}))
}

pub fn login() -> Result<Value> {
    ensure!(
        io::stdin().is_terminal(),
        "owner login requires a terminal and a private display"
    );

    if home()?.join("profile").is_dir() {
        eprintln!("Checking your saved Flow session…");
        match verify() {
            Ok(report) => {
                eprintln!("Signed in. Flow is ready.");
                return Ok(report);
            }
            Err(e) if e.to_string().contains("owner login required") => {}
            Err(e) => return Err(e),
        }
    }
    ensure!(
        !cfg!(target_os = "linux")
            || std::env::var_os("DISPLAY").is_some()
            || std::env::var_os("WAYLAND_DISPLAY").is_some(),
        "owner login requires a private display"
    );
    let (dir, lock) = profile()?;
    let mut cmd = chrome(&dir, false)?;
    cmd.arg("https://flow.google.com/");
    eprintln!(
        "Sign in to Google in the new Flow window. It will close automatically when your projects are ready."
    );
    {
        let mut browser = Browser::spawn(cmd, None, Mode::Headed, lock)?;
        wait_for_flow(
            &mut browser,
            "https://flow.google.com",
            Duration::from_secs(900),
        )?;
    }
    eprintln!("Verifying your saved session…");
    let result = verify()?;
    eprintln!("Signed in. Flow is ready.");
    Ok(result)
}

pub fn open_interactive(project: Option<Uuid>) -> Result<Value> {
    ensure!(
        io::stdin().is_terminal(),
        "open requires an interactive terminal and a private display"
    );
    ensure!(
        !cfg!(target_os = "linux")
            || std::env::var_os("DISPLAY").is_some()
            || std::env::var_os("WAYLAND_DISPLAY").is_some(),
        "open requires a display"
    );
    let _ = crate::worker::send(&["stop"], Value::Null, None, vec![]);
    let (dir, _lock) = profile()?;
    let url = project.map_or_else(
        || "https://flow.google.com/".to_owned(),
        |id| format!("https://flow.google.com/project/{id}"),
    );
    let mut cmd = chrome(&dir, false)?;
    cmd.arg(&url).stdin(Stdio::null());
    eprintln!("Flow opened in Chrome. Close the browser window when finished.");
    let mut child = cmd.spawn().context("browser launch failed")?;
    let _ = child.wait();
    Ok(json!({"opened":true,"url":url,"closed":true}))
}

fn wait_for_flow(browser: &mut Browser, origin: &str, timeout: Duration) -> Result<()> {
    let deadline = Instant::now() + timeout;
    let mut seen = browser.session.is_string();
    let mut failed_target = Value::Null;
    let mut attached = Value::Null;
    let prefix = format!("{origin}/");
    while Instant::now() < deadline {
        if browser.process.try_wait()?.is_some() {
            return Ok(());
        }
        let current = browser.session.take();
        let reply = browser.call_until(
            "Target.getTargets",
            json!({}),
            Instant::now() + Duration::from_secs(5),
        );
        browser.session = current;
        let targets = match reply {
            Ok(v) => v,
            Err(e)
                if e.to_string().contains("disconnected")
                    || browser.process.try_wait()?.is_some() =>
            {
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        let pages = targets["targetInfos"]
            .as_array()
            .context("missing login window list")?;
        if !pages.iter().any(|t| t["type"] == "page") {
            if seen {
                return Ok(());
            }
        } else {
            seen = true;
            let flow = pages.iter().find(|t| {
                t["type"] == "page"
                    && t["url"]
                        .as_str()
                        .and_then(|u| u.strip_prefix(&prefix))
                        .is_some_and(|p| {
                            p.is_empty() || p.starts_with("project/") || p.starts_with('?')
                        })
            });
            if let Some(page) = flow {
                if attached != page["targetId"] {
                    browser.session = Value::Null;
                    if let Err(error) = browser.attach_page(&page["targetId"]) {
                        if failed_target == page["targetId"] {
                            return Err(error);
                        }
                        failed_target = page["targetId"].clone();
                        attached = Value::Null;
                        std::thread::sleep(Duration::from_millis(400));
                        continue;
                    }
                    failed_target = Value::Null;
                    attached = page["targetId"].clone();
                }
                let check = format!(
                    r#"location.origin==={} && !document.querySelector('[role=dialog],flow-upload-consent-dialog') && !({}) && !!document.querySelector('flow-projects-page button, flow-projects-grid button, flow-home-page button[role=tab], .settings-trigger-button, [contenteditable=true], a[href*="/project/"]')"#,
                    json!(origin),
                    super::VISIBLE_CHALLENGE_JS
                );
                if browser
                    .call_until(
                        "Runtime.evaluate",
                        json!({"expression":check,"returnByValue":true}),
                        Instant::now() + Duration::from_secs(3),
                    )
                    .is_ok_and(|r| r["result"]["value"] == true)
                {
                    return Ok(());
                }
            }
        }
        std::thread::sleep(Duration::from_millis(400));
    }
    bail!("login timed out, run gflow-rs login to continue")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "disposable Chromium profile with a loopback project"]
    fn login_detects_ready_project_and_last_window_close() -> Result<()> {
        for close in [false, true] {
            let (mut b, origin) = serve_test_page(
                "<button class='settings-trigger-button'>Settings</button>".into(),
                Uuid::new_v4(),
                Mode::Headless,
            )?;
            b.eval("document.querySelector('button').remove();true")?;
            if close {
                b.eval("setTimeout(()=>window.close(),150);true")?;
            } else {
                b.eval("setTimeout(()=>document.body.innerHTML='<flow-projects-page><button>New</button></flow-projects-page>',150);true")?;
            }
            wait_for_flow(&mut b, &origin, Duration::from_secs(5))?;
        }
        Ok(())
    }
}
