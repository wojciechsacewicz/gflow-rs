use super::*;
use browser::{Browser, Mode};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::PermissionsExt,
        io::AsRawFd,
        net::{UnixListener, UnixStream},
        process::CommandExt,
    },
    process::{Command, Stdio},
    time::Duration,
};

const PROTOCOL: &str = concat!(env!("CARGO_PKG_VERSION"), "/browser-pin-1");

fn socket() -> Result<PathBuf> {
    let root = home()?;
    ensure!(
        root.metadata()?.permissions().mode() & 0o077 == 0,
        "profile directory must be private"
    );
    Ok(root.join("worker.sock"))
}
fn connect() -> Result<Option<UnixStream>> {
    match UnixStream::connect(socket()?) {
        Ok(s) => Ok(Some(s)),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e.into()),
    }
}
fn start() -> Result<UnixStream> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg("__worker")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .current_dir(home()?)
        .process_group(0)
        .spawn()?;
    for _ in 0..200 {
        if let Some(s) = connect()? {
            return Ok(s);
        }
        ensure!(child.try_wait()?.is_none(), "could not start Flow worker");
        std::thread::sleep(Duration::from_millis(10));
    }
    bail!("Flow worker startup timeout")
}
pub fn send(
    args: &[&str],
    input: Value,
    batch_id: Option<Uuid>,
    digests: Vec<String>,
) -> Result<Value> {
    let mode = if args == ["stop"] {
        None
    } else {
        Some(Mode::configured()?)
    };
    let root = home()?;
    let gate = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("queue"))?;
    gate.lock()?;
    if mode.is_some()
        && std::env::var_os("GFLOW_RS_CHROME").is_some()
        && root.join("browser.json").try_exists()?
    {
        browser::pin::resolve(&root, false, None)?;
    }
    let mut s = match connect()? {
        Some(s) => s,
        None if args == ["stop"] => return Ok(json!({"stopped":false})),
        None => start()?,
    };
    s.set_read_timeout(Some(Duration::from_secs(1000)))?;
    serde_json::to_writer(
        &mut s,
        &json!({"args":args,"batch_id":batch_id,"digests":digests,"browser_mode":mode,"input":input,"version":PROTOCOL}),
    ).map_err(|_|diagnostics::worker_lost(&input))?;
    s.write_all(b"\n")
        .map_err(|_| diagnostics::worker_lost(&input))?;
    let mut line = String::new();
    BufReader::new(s)
        .read_line(&mut line)
        .map_err(|_| diagnostics::worker_lost(&input))?;
    let result: Value =
        serde_json::from_str(&line).map_err(|_| diagnostics::worker_lost(&input))?;
    if result["detail"].is_string() {
        return Err(diagnostics::JobReport(result).into());
    }
    Ok(result)
}
fn handle(msg: Value, session: &mut Option<Browser>) -> Result<Value> {
    let args = msg["args"]
        .as_array()
        .context("missing command")?
        .iter()
        .map(|s| s.as_str().unwrap_or(""))
        .collect::<Vec<_>>();
    ensure!(
        msg["version"] == PROTOCOL,
        "worker version changed, run gflow-rs stop"
    );
    let mode: Mode =
        serde_json::from_value(msg["browser_mode"].clone()).context("invalid browser mode")?;
    let owner = serde_json::from_value(msg["batch_id"].clone())?;
    dispatch::execute(
        &args,
        msg["input"].clone(),
        mode,
        session,
        owner,
        serde_json::from_value(msg["digests"].clone())?,
    )
}
pub fn serve() -> Result<()> {
    let path = socket()?;
    let lease = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home()?.join("daemon.lock"))?;
    lease.try_lock()?;
    if path.exists() {
        fs::remove_file(&path)?
    }
    let listener = UnixListener::bind(&path)?;
    loop {
        let mut poll = libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        if unsafe { libc::poll(&mut poll, 1, 90000) } <= 0 {
            break;
        }
        let (mut client, _) = listener.accept()?;
        client.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut line = String::new();
        if BufReader::new(&client)
            .take(1 << 20)
            .read_line(&mut line)
            .is_err()
        {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if msg["args"] == json!(["stop"]) {
            let _ = writeln!(client, "{}", json!({"stopped":true}));
            break;
        }
        let mut session = None;
        let result = handle(msg, &mut session);
        drop(session);
        let _ = writeln!(client, "{}", response(result));
        drop(client);
    }
    fs::remove_file(path)?;
    Ok(())
}
