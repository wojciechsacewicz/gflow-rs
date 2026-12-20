use super::*;
use std::path::Path;

#[derive(Deserialize, serde::Serialize, PartialEq)]
pub(crate) struct Pin {
    pub path: PathBuf,
    pub version: String,
}

fn number(value: &str) -> Result<[u32; 4]> {
    value
        .split('.')
        .map(str::parse)
        .collect::<Result<Vec<_>, _>>()?
        .try_into()
        .map_err(|_| anyhow::anyhow!("expected four Chrome version components"))
}

fn probe(path: &Path) -> Result<String> {
    #[cfg(unix)]
    let output = Command::new(path).arg("--version").output()?;
    #[cfg(windows)]
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-Item -LiteralPath $env:GFLOW_BINARY).VersionInfo.ProductVersion",
        ])
        .env("GFLOW_BINARY", path)
        .output()?;
    ensure!(output.status.success(), "Chrome version check failed");
    String::from_utf8(output.stdout)?
        .split_whitespace()
        .find(|token| number(token).is_ok())
        .map(str::to_owned)
        .context("cannot determine exact Chrome version")
}

pub(crate) fn resolve(root: &Path, initialize: bool, upgrade: Option<&str>) -> Result<Pin> {
    let file = root.join("browser.json");
    let previous: Option<Pin> = match fs::read(&file) {
        Ok(bytes) => Some(serde_json::from_slice(&bytes).context("invalid browser pin")?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let path = if std::env::var_os("GFLOW_RS_CHROME").is_none()
        && let Some(pin) = &previous
    {
        pin.path.clone()
    } else {
        platform::browser()
            .context("Chrome not found, set GFLOW_RS_CHROME to an absolute executable path")?
    };
    ensure!(
        path.is_absolute() && platform::executable(&path),
        "Chrome not found at pinned location"
    );
    let path = path.canonicalize()?;
    if let Some(pin) = &previous
        && upgrade.is_none()
    {
        ensure!(
            pin.path == path,
            "Chrome path differs from pin, unset GFLOW_RS_CHROME"
        );
    }
    let version = probe(&path)?;
    let actual = number(&version)?;
    if let Some(target) = upgrade {
        ensure!(
            version == target,
            "expected Chrome {target}, found {version}"
        );
    }
    if let Some(pin) = &previous {
        let old = number(&pin.version)?;
        ensure!(
            actual >= old,
            "Chrome downgrade blocked from {} to {version}",
            pin.version
        );
        ensure!(
            upgrade.is_some() || version == pin.version,
            "Chrome pinned to {}, found {version}. To approve run gflow-rs browser pin {version}",
            pin.version
        );
    }
    match fs::read_to_string(root.join("profile/Last Version")) {
        Ok(last) => ensure!(
            actual >= number(last.trim()).context("invalid profile Last Version")?,
            "Chrome downgrade blocked by profile Last Version"
        ),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    let pin = Pin { path, version };
    if initialize && previous.as_ref() != Some(&pin) {
        let tmp = root.join(format!(".browser-{}", Uuid::new_v4()));
        let mut out = platform::file().create_new(true).write(true).open(&tmp)?;
        serde_json::to_writer(&mut out, &pin)?;
        out.sync_all()?;
        drop(out);
        fs::rename(tmp, file)?;
    }
    Ok(pin)
}

pub(crate) fn approve(target: &str) -> Result<Value> {
    number(target)?;
    let (dir, _lock) = profile()?;
    let pin = resolve(dir.parent().unwrap(), true, Some(target))?;
    Ok(json!({"chrome_version":pin.version,"pinned":true}))
}
