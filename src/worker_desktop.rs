use super::*;
use browser::Mode;
use std::{
    io::Write,
    process::{Command, Stdio},
};

pub fn send(
    args: &[&str],
    input: Value,
    batch_id: Option<Uuid>,
    digests: Vec<String>,
) -> Result<Value> {
    let root = home()?;
    ensure!(
        platform::private(&root)?,
        "profile directory must be private"
    );
    let gate = platform::file()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("queue"))?;
    gate.lock()?;
    if args == ["stop"] {
        return Ok(json!({"stopped":false}));
    }
    let mut cmd = Command::new(std::env::current_exe()?);
    platform::background(&mut cmd);
    let mut child = cmd
        .arg("__worker")
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    serde_json::to_writer(
        child.stdin.take().context("missing worker input")?,
        &json!({"args":args,"batch_id":batch_id,"digests":digests,"input":input}),
    )
    .map_err(|_| diagnostics::worker_lost(&input))?;
    let output = child
        .wait_with_output()
        .map_err(|_| diagnostics::worker_lost(&input))?;
    let result: Value =
        serde_json::from_slice(&output.stdout).map_err(|_| diagnostics::worker_lost(&input))?;
    if result["detail"].is_string() {
        return Err(diagnostics::JobReport(result).into());
    }
    Ok(result)
}

#[derive(Deserialize)]
struct Message {
    args: Vec<String>,
    input: Value,
    batch_id: Option<Uuid>,
    digests: Vec<String>,
}

pub fn serve() -> Result<()> {
    let request: Message = serde_json::from_reader(io::stdin().lock().take(1 << 20))?;
    let lease = platform::file()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home()?.join("daemon.lock"))?;
    lease.lock()?;
    let args: Vec<_> = request.args.iter().map(String::as_str).collect();
    let mut session = None;
    let result = dispatch::execute(
        &args,
        request.input,
        Mode::configured()?,
        &mut session,
        request.batch_id,
        request.digests,
    );
    writeln!(io::stdout(), "{}", response(result))?;
    Ok(())
}
