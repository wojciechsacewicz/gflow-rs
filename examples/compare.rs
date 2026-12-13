use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    time::Instant,
};

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn measure(program: &Path, rust: bool, home: &Path) -> Result<Value> {
    let command = || {
        let mut c = Command::new(program);
        c.current_dir(home)
            .env_clear()
            .env("HOME", home)
            .env("TMPDIR", home)
            .env("LANG", "C.UTF-8")
            .env("PATH", "/usr/bin:/bin")
            .env("GFLOW_CLI_UPDATE_CHECK", "off")
            .env("GFLOW_CLI_TELEMETRY", "off");
        c
    };
    let mut cli = command();
    cli.arg("capabilities");
    if !rust {
        cli.arg("--json");
    }
    let start = Instant::now();
    let output = cli.output()?;
    let cli_us = start.elapsed().as_micros();
    ensure!(output.status.success(), "capabilities failed");
    let cli_bytes = output.stdout.len();
    let doc: Value = serde_json::from_slice(&output.stdout)?;
    ensure!(
        if rust {
            doc["commands"].is_array()
        } else {
            doc["capabilities"].is_object()
        },
        "missing capability data"
    );
    let mut mcp = command();
    mcp.arg("mcp").stdin(Stdio::piped()).stdout(Stdio::piped());
    if !rust {
        mcp.arg("run");
    }
    let start = Instant::now();
    let mut server = Server(mcp.spawn()?);
    let mut input = server.0.stdin.take().context("missing stdin")?;
    let mut output = BufReader::new(server.0.stdout.take().context("missing stdout")?);
    let mut reply = |id: u32| -> Result<Value> {
        let mut line = String::new();
        ensure!(output.read_line(&mut line)? > 0, "server disconnected");
        let v: Value = serde_json::from_str(&line)?;
        ensure!(
            v["id"] == id && v["result"].is_object(),
            "invalid MCP response to {id}"
        );
        Ok(v)
    };
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"compare","version":"1"}}})
    )?;
    let hello = reply(1)?;
    let init_us = start.elapsed().as_micros();
    ensure!(
        hello["result"]["protocolVersion"] == "2025-06-18",
        "protocol version mismatch"
    );
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    )?;
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}})
    )?;
    let tools = reply(2)?;
    let tools_us = start.elapsed().as_micros();
    let count = tools["result"]["tools"]
        .as_array()
        .context("no tools")?
        .len();
    ensure!(count > 0, "empty tool list");
    drop(input);
    ensure!(server.0.wait()?.success(), "server exit failed");
    Ok(
        json!({"cli_us":cli_us,"init_us":init_us,"tools_us":tools_us,"tool_count":count,"cli_bytes":cli_bytes}),
    )
}

fn main() -> Result<()> {
    ensure!(
        fs::read_to_string("/proc/net/dev")?
            .lines()
            .skip(2)
            .all(|s| s.trim_start().starts_with("lo:")),
        "requires an isolated network namespace with only loopback"
    );
    let args: Vec<_> = env::args_os()
        .skip(1)
        .map(fs::canonicalize)
        .collect::<std::io::Result<_>>()?;
    ensure!(args.len() == 2, "expected paths to gflow and gflow-rs");
    let tmp = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&tmp)?;
    let result = (|| -> Result<()> {
        for name in ["gflow-cli", "gflow-rs"] {
            fs::create_dir(tmp.join(name))?;
        }
        for i in 0..=20 {
            for j in 0..2 {
                let idx = (i + j) % 2;
                let name = ["gflow-cli", "gflow-rs"][idx];
                let mut row = measure(&args[idx], idx == 1, &tmp.join(name)).context(name)?;
                if i > 0 {
                    row["tool"] = json!(name);
                    row["pair"] = json!(i);
                    println!("{row}");
                }
            }
        }
        Ok(())
    })();
    fs::remove_dir_all(tmp)?;
    result
}
