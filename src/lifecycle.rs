use super::*;
use std::{
    io::IsTerminal,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, SystemTime},
};

const LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/wojciechsacewicz/gflow-rs/releases/latest";
const RELEASE_DOWNLOAD_PREFIX: &str =
    "https://github.com/wojciechsacewicz/gflow-rs/releases/download/";

const TERMINAL_STATES: &[&str] = &[
    "complete",
    "refused",
    "stopped_before_submit",
    "failed_before_submit",
    "project_created",
    "project_named",
    "uploaded",
    "cancelled",
];

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn logout() -> Result<Value> {
    ensure!(
        io::stdin().is_terminal(),
        "logout requires an interactive terminal"
    );
    let _ = worker::send(&["stop"], Value::Null, None, vec![]);
    let (dir, _lock) = browser::profile()?;
    let removed = if dir.exists() {
        fs::remove_dir_all(&dir)?;
        true
    } else {
        false
    };
    Ok(json!({
        "logged_out": true,
        "profile_removed": removed,
        "data_preserved": true
    }))
}

pub fn clean(args: &[&str]) -> Result<Value> {
    let (days, yes) = parse_clean_args(args)?;
    let root = home()?;
    let eligible = scan_cleanable_jobs(&root, days)?;
    let bytes: u64 = eligible.iter().map(|(_, size)| *size).sum();
    if !yes {
        let cmd = if days > 0 {
            format!("gflow-rs clean --older-than {days} --yes")
        } else {
            "gflow-rs clean --yes".to_owned()
        };
        return Ok(json!({
            "dry_run": true,
            "older_than_days": days,
            "jobs": eligible.len(),
            "bytes": bytes,
            "preserved": ["profile", "batches", "active_jobs", "uncertain_jobs"],
            "command": cmd
        }));
    }
    ensure!(
        io::stdin().is_terminal(),
        "clean --yes requires an interactive terminal"
    );
    let mut removed = 0usize;
    let mut freed = 0u64;
    for (path, size) in eligible {
        if fs::remove_dir_all(&path).is_ok() {
            removed += 1;
            freed += size;
        }
    }
    Ok(json!({
        "dry_run": false,
        "older_than_days": days,
        "removed_jobs": removed,
        "freed_bytes": freed
    }))
}

pub fn uninstall(args: &[&str]) -> Result<Value> {
    let (keep_media, yes) = parse_uninstall_args(args)?;
    let root = home()?;
    let exe = std::env::current_exe().context("cannot locate gflow-rs executable")?;
    let bytes = uninstall_bytes(&root, keep_media);
    let mut manual = detect_skill_dirs();
    if !yes {
        let cmd = if keep_media {
            "gflow-rs uninstall --keep-media --yes"
        } else {
            "gflow-rs uninstall --yes"
        };
        return Ok(json!({
            "dry_run": true,
            "data_dir": root,
            "binary": exe,
            "keep_media": keep_media,
            "bytes": bytes,
            "manual_cleanup": manual,
            "command": cmd
        }));
    }
    ensure!(
        io::stdin().is_terminal(),
        "uninstall --yes requires an interactive terminal"
    );
    let _ = worker::send(&["stop"], Value::Null, None, vec![]);
    ensure_no_active_work(&root)?;
    if keep_media {
        remove_non_media(&root)?;
    } else if root.exists() {
        fs::remove_dir_all(&root)?;
    }
    let binary_removed = remove_self_binary(&exe, &mut manual);
    Ok(json!({
        "dry_run": false,
        "uninstalled": true,
        "data_removed": true,
        "keep_media": keep_media,
        "binary": exe,
        "binary_removed": binary_removed,
        "freed_bytes": bytes,
        "manual_cleanup": manual
    }))
}

pub fn update(args: &[&str]) -> Result<Value> {
    let check_only = match args {
        [] => false,
        ["--check"] => true,
        _ => bail!("usage: gflow-rs update [--check]"),
    };
    ensure!(
        platform::available("curl"),
        "curl is required for gflow-rs update"
    );
    let current = env!("CARGO_PKG_VERSION");
    let release = fetch_latest_release()?;
    let tag = release["tag_name"]
        .as_str()
        .context("missing latest release tag")?;
    let latest = tag.strip_prefix('v').unwrap_or(tag);
    let url = release["html_url"].as_str().unwrap_or_default();
    let newer = is_newer(current, latest)?;
    if check_only || !newer {
        return Ok(json!({
            "current": current,
            "latest": latest,
            "up_to_date": !newer,
            "updated": false,
            "url": url
        }));
    }
    ensure!(
        io::stdin().is_terminal(),
        "update requires an interactive terminal, use gflow-rs update --check to inspect"
    );
    let asset_name = release_asset(latest)?;
    let sums_name = format!("gflow-rs-{latest}-SHA256SUMS");
    let assets = release["assets"]
        .as_array()
        .context("missing release assets")?;
    let asset_url = find_asset_url(assets, &asset_name)?;
    let sums_url = find_asset_url(assets, &sums_name)?;
    let temp = TempDir(std::env::temp_dir().join(format!("gflow-rs-update-{}", Uuid::new_v4())));
    platform::directory().recursive(true).create(&temp.0)?;
    let archive_path = temp.0.join(&asset_name);
    let sums_path = temp.0.join(&sums_name);
    download_https(sums_url, &sums_path)?;
    let sums_text = fs::read_to_string(&sums_path)?;
    let expected = expected_sha256(&sums_text, &asset_name)
        .with_context(|| format!("missing checksum for {asset_name}"))?;
    download_https(asset_url, &archive_path)?;
    let actual = media::digest(&archive_path)?;
    ensure!(
        actual == expected,
        "checksum mismatch for {asset_name}, update aborted"
    );
    let extract_dir = temp.0.join("extract");
    platform::directory().create(&extract_dir)?;
    let new_bin = extract_binary(&archive_path, &extract_dir)?;
    verify_extracted_version(&new_bin, latest)?;
    let _ = worker::send(&["stop"], Value::Null, None, vec![]);
    let exe = std::env::current_exe().context("cannot locate current executable")?;
    install_binary(&new_bin, &exe)?;
    Ok(json!({
        "current": current,
        "latest": latest,
        "up_to_date": false,
        "updated": true,
        "path": exe,
        "sha256": actual,
        "url": url
    }))
}

fn parse_clean_args(args: &[&str]) -> Result<(u64, bool)> {
    let mut days = 0u64;
    let mut yes = false;
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--yes" => {
                yes = true;
                i += 1;
            }
            "--older-than" => {
                let raw = args
                    .get(i + 1)
                    .context("expected day count after --older-than")?;
                let trimmed = raw.strip_suffix('d').unwrap_or(raw);
                days = trimmed
                    .parse::<u64>()
                    .context("invalid --older-than day count")?;
                i += 2;
            }
            _ => bail!("usage: gflow-rs clean [--older-than DAYS] [--yes]"),
        }
    }
    Ok((days, yes))
}

fn parse_uninstall_args(args: &[&str]) -> Result<(bool, bool)> {
    let mut keep_media = false;
    let mut yes = false;
    for arg in args {
        match *arg {
            "--keep-media" => keep_media = true,
            "--yes" => yes = true,
            _ => bail!("usage: gflow-rs uninstall [--keep-media] [--yes]"),
        }
    }
    Ok((keep_media, yes))
}

fn dir_bytes(path: &Path) -> u64 {
    let Ok(meta) = path.symlink_metadata() else {
        return 0;
    };
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| dir_bytes(&entry.path()))
        .sum()
}

fn job_active(dir: &Path) -> bool {
    let active = dir.join("active");
    let Ok(file) = platform::file().read(true).write(true).open(&active) else {
        return false;
    };
    file.try_lock().is_err()
}

fn scan_cleanable_jobs(root: &Path, older_than_days: u64) -> Result<Vec<(PathBuf, u64)>> {
    let cutoff = older_than_days
        .checked_mul(86_400)
        .and_then(|secs| SystemTime::now().checked_sub(Duration::from_secs(secs)));
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(root) else {
        return Ok(out);
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if Uuid::parse_str(&name.to_string_lossy()).is_err() {
            continue;
        }
        let path = entry.path();
        if !path.is_dir() || job_active(&path) {
            continue;
        }
        let status_path = path.join("status.json");
        let Ok(meta) = status_path.symlink_metadata() else {
            continue;
        };
        if !meta.is_file() || meta.len() > 1 << 20 {
            continue;
        }
        if let Some(cutoff_time) = cutoff
            && meta.modified().is_ok_and(|mtime| mtime > cutoff_time)
        {
            continue;
        }
        let Ok(raw) = fs::read(&status_path) else {
            continue;
        };
        let Ok(status) = serde_json::from_slice::<Value>(&raw) else {
            continue;
        };
        if status["state"]
            .as_str()
            .is_some_and(|state| TERMINAL_STATES.contains(&state))
        {
            out.push((path.clone(), dir_bytes(&path)));
        }
    }
    Ok(out)
}

fn has_media_file(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .path()
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "png" | "jpg" | "jpeg" | "webp" | "mp4" | "svg"
                )
            })
    })
}

fn uninstall_bytes(root: &Path, keep_media: bool) -> u64 {
    if !keep_media {
        return dir_bytes(root);
    }
    let Ok(entries) = fs::read_dir(root) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let s = name.to_string_lossy();
            if s == "downloads" {
                return false;
            }
            if Uuid::parse_str(&s).is_ok() && has_media_file(&entry.path()) {
                return false;
            }
            true
        })
        .map(|entry| dir_bytes(&entry.path()))
        .sum()
}

fn ensure_no_active_work(root: &Path) -> Result<()> {
    ensure!(
        !root.join("profile/SingletonLock").is_symlink(),
        "profile open in another browser, close it before uninstalling"
    );
    let lock_path = root.join("lock");
    if lock_path.exists() {
        let lock = platform::file().write(true).open(&lock_path)?;
        lock.try_lock()
            .context("Flow profile busy, wait for the current job before uninstalling")?;
    }
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            if Uuid::parse_str(&entry.file_name().to_string_lossy()).is_ok()
                && entry.path().is_dir()
                && job_active(&entry.path())
            {
                bail!("active job running, wait or stop jobs before uninstalling");
            }
        }
    }
    Ok(())
}

fn remove_non_media(root: &Path) -> Result<()> {
    let Ok(entries) = fs::read_dir(root) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let s = name.to_string_lossy();
        let path = entry.path();
        if s == "downloads" {
            continue;
        }
        if Uuid::parse_str(&s).is_ok() && path.is_dir() && has_media_file(&path) {
            continue;
        }
        if path.is_dir() {
            fs::remove_dir_all(&path)?;
        } else {
            let _ = fs::remove_file(&path);
        }
    }
    Ok(())
}

fn detect_skill_dirs() -> Vec<String> {
    let Some(base) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) else {
        return vec![];
    };
    let base = PathBuf::from(base);
    [
        ".agents/skills/gflow-rs",
        ".claude/skills/gflow-rs",
        ".codex/skills/gflow-rs",
    ]
    .into_iter()
    .map(|rel| base.join(rel))
    .filter(|p| p.exists())
    .map(|p| format!("remove optional skill directory: {}", p.display()))
    .collect()
}

fn remove_self_binary(exe: &Path, manual: &mut Vec<String>) -> bool {
    #[cfg(unix)]
    {
        if fs::remove_file(exe).is_ok() {
            return true;
        }
        manual.push(format!("remove executable manually: rm {}", exe.display()));
        false
    }
    #[cfg(windows)]
    {
        manual.push(format!(
            "remove executable after exit: Remove-Item '{}'",
            exe.display()
        ));
        false
    }
}

fn fetch_latest_release() -> Result<Value> {
    let output = Command::new("curl")
        .args([
            "-q",
            "--silent",
            "--show-error",
            "--fail",
            "--location",
            "--proto",
            "=https",
            "--max-time",
            "30",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: gflow-rs",
            LATEST_RELEASE_API,
        ])
        .stdin(Stdio::null())
        .output()
        .context("failed to query GitHub releases")?;
    ensure!(
        output.status.success(),
        "failed to fetch latest release metadata"
    );
    serde_json::from_slice(&output.stdout).context("invalid GitHub release metadata")
}

fn download_https(url: &str, dest: &Path) -> Result<()> {
    ensure!(
        url.starts_with(RELEASE_DOWNLOAD_PREFIX)
            && !url.contains(['"', '\\'])
            && !url.contains(char::is_whitespace)
            && !url.contains(char::is_control),
        "untrusted release download URL"
    );
    let file = platform::file().create_new(true).write(true).open(dest)?;
    let status = Command::new("curl")
        .args([
            "-q",
            "--silent",
            "--show-error",
            "--fail",
            "--location",
            "--proto",
            "=https",
            "--max-filesize",
            "67108864",
            "--max-time",
            "120",
            url,
        ])
        .stdin(Stdio::null())
        .stdout(file)
        .status()
        .context("failed to run curl")?;
    ensure!(status.success(), "release download failed");
    Ok(())
}

fn find_asset_url<'a>(assets: &'a [Value], name: &str) -> Result<&'a str> {
    assets
        .iter()
        .find(|asset| asset["name"].as_str() == Some(name))
        .and_then(|asset| asset["browser_download_url"].as_str())
        .with_context(|| format!("release asset {name} not found"))
}

fn release_asset(version: &str) -> Result<String> {
    let suffix = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "linux-amd64.tar.gz",
        ("linux", "aarch64") => "linux-arm64.tar.gz",
        ("macos", "x86_64") => "macos-amd64.tar.gz",
        ("macos", "aarch64") => "macos-arm64.tar.gz",
        ("windows", "x86_64") => "windows-amd64.zip",
        (os, arch) => bail!("no prebuilt release archive for {os}/{arch}"),
    };
    Ok(format!("gflow-rs-{version}-{suffix}"))
}

fn parse_semver(raw: &str) -> Result<(u64, u64, u64)> {
    let clean = raw.strip_prefix('v').unwrap_or(raw);
    let mut parts = clean.split('.');
    let major = parts
        .next()
        .context("missing major version")?
        .parse::<u64>()?;
    let minor = parts
        .next()
        .context("missing minor version")?
        .parse::<u64>()?;
    let patch = parts
        .next()
        .context("missing patch version")?
        .parse::<u64>()?;
    ensure!(parts.next().is_none(), "unsupported version format");
    Ok((major, minor, patch))
}

fn is_newer(current: &str, latest: &str) -> Result<bool> {
    Ok(parse_semver(latest)? > parse_semver(current)?)
}

fn expected_sha256(sums: &str, filename: &str) -> Option<String> {
    for line in sums.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(raw_name) = parts.next() else {
            continue;
        };
        let name = raw_name.trim_start_matches('*');
        if name == filename && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn extract_binary(archive: &Path, dest: &Path) -> Result<PathBuf> {
    let bin_name = if cfg!(windows) {
        "gflow-rs.exe"
    } else {
        "gflow-rs"
    };
    let flag = if cfg!(windows) { "-xf" } else { "-xzf" };
    let status = Command::new("tar")
        .arg(flag)
        .arg(archive)
        .arg("-C")
        .arg(dest)
        .arg(bin_name)
        .stdin(Stdio::null())
        .status()
        .context("failed to run tar")?;
    ensure!(status.success(), "failed to extract release archive");
    let bin = dest.join(bin_name);
    ensure!(bin.is_file(), "extracted binary missing");
    Ok(bin)
}

fn verify_extracted_version(bin: &Path, expected: &str) -> Result<()> {
    let output = Command::new(bin)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .context("failed to execute downloaded binary")?;
    ensure!(
        output.status.success(),
        "downloaded binary failed --version"
    );
    let info: Value = serde_json::from_slice(&output.stdout)?;
    ensure!(
        info["version"].as_str() == Some(expected),
        "downloaded binary version mismatch"
    );
    Ok(())
}

fn install_binary(source: &Path, target: &Path) -> Result<()> {
    let parent = target.parent().context("missing executable directory")?;
    let staged = parent.join(format!(".gflow-rs-update-{}.tmp", Uuid::new_v4().simple()));
    fs::copy(source, &staged).context("cannot write updated executable in install directory")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o755))?;
        if let Err(err) = fs::rename(&staged, target) {
            let _ = fs::remove_file(&staged);
            return Err(err).context("cannot replace current executable");
        }
    }
    #[cfg(windows)]
    {
        let backup = target.with_extension("exe.old");
        let _ = fs::remove_file(&backup);
        fs::rename(target, &backup).context("cannot move running executable aside")?;
        if let Err(err) = fs::rename(&staged, target) {
            let _ = fs::rename(&backup, target);
            let _ = fs::remove_file(&staged);
            return Err(err).context("cannot install updated executable");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_and_sha256sums_parsing() -> Result<()> {
        assert!(is_newer("0.6.2", "0.6.3")?);
        assert!(is_newer("0.6.2", "0.7.0")?);
        assert!(!is_newer("0.6.3", "0.6.3")?);
        assert!(!is_newer("0.6.3", "0.6.2")?);
        assert!(parse_semver("0.6").is_err());

        let sums = "\n\
0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  gflow-rs-0.6.3-linux-arm64.tar.gz\n\
\n\
fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210 *gflow-rs-0.6.3-windows-amd64.zip\n";
        assert_eq!(
            expected_sha256(sums, "gflow-rs-0.6.3-linux-arm64.tar.gz").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(
            expected_sha256(sums, "gflow-rs-0.6.3-windows-amd64.zip").as_deref(),
            Some("fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210")
        );
        assert!(expected_sha256(sums, "other.tar.gz").is_none());
        Ok(())
    }

    #[test]
    fn clean_scanner_skips_uncertain_jobs_and_profile() -> Result<()> {
        let root = TempDir(std::env::temp_dir().join(Uuid::new_v4().to_string()));
        fs::create_dir_all(root.0.join("profile"))?;
        fs::write(root.0.join("profile/cookies"), b"secret")?;

        let done_id = Uuid::new_v4();
        let done_dir = root.0.join(done_id.to_string());
        fs::create_dir(&done_dir)?;
        fs::write(done_dir.join("status.json"), r#"{"state":"complete"}"#)?;
        fs::write(done_dir.join("image.png"), vec![1u8; 64])?;

        let uncertain_id = Uuid::new_v4();
        let uncertain_dir = root.0.join(uncertain_id.to_string());
        fs::create_dir(&uncertain_dir)?;
        fs::write(
            uncertain_dir.join("status.json"),
            r#"{"state":"submission_uncertain"}"#,
        )?;

        let found = scan_cleanable_jobs(&root.0, 0)?;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, done_dir);
        assert!(found[0].1 >= 64);

        let keep_bytes = uninstall_bytes(&root.0, true);
        let full_bytes = uninstall_bytes(&root.0, false);
        assert!(keep_bytes < full_bytes);
        Ok(())
    }

    #[test]
    fn cli_arg_parsers_validate_flags() -> Result<()> {
        assert_eq!(parse_clean_args(&[])?, (0, false));
        assert_eq!(
            parse_clean_args(&["--older-than", "30d", "--yes"])?,
            (30, true)
        );
        assert!(parse_clean_args(&["--older-than"]).is_err());
        assert!(parse_clean_args(&["--unknown"]).is_err());

        assert_eq!(parse_uninstall_args(&[])?, (false, false));
        assert_eq!(
            parse_uninstall_args(&["--keep-media", "--yes"])?,
            (true, true)
        );
        assert!(parse_uninstall_args(&["--force"]).is_err());
        Ok(())
    }
}
