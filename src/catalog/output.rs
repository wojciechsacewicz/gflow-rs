use super::*;

pub fn directory_target(path: &Path) -> bool {
    path.is_dir()
        || (!path.exists()
            && (path.extension().is_none() || path.as_os_str().to_string_lossy().ends_with('/')))
}

pub fn output_parent(path: &Path) -> Result<PathBuf> {
    let raw = path.as_os_str().to_string_lossy();
    ensure!(
        !raw.ends_with("/.") && !(cfg!(windows) && raw.ends_with("\\.")),
        "invalid output path ending in dot component"
    );
    let absolute = std::env::current_dir()?.join(path);
    let mut parent = if directory_target(path) {
        absolute.as_path()
    } else {
        absolute.parent().context("invalid output path")?
    };
    let mut missing = Vec::new();
    while !parent.try_exists()? {
        ensure!(!parent.is_symlink(), "invalid output path");
        missing.push(parent.file_name().context("invalid output path")?);
        parent = parent.parent().context("invalid output path")?;
    }
    ensure!(parent.is_dir(), "output parent is not a directory");
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::CString::new(parent.as_os_str().as_bytes())?;
        ensure!(
            unsafe { libc::access(name.as_ptr(), libc::W_OK | libc::X_OK) } == 0,
            "output directory is not writable"
        );
    }
    let mut resolved = parent.canonicalize()?;
    ensure!(
        !resolved.starts_with(home()?.canonicalize()?),
        "choose an output outside private storage"
    );
    for name in missing.into_iter().rev() {
        resolved.push(name);
    }
    Ok(resolved)
}

fn check_out(out: Option<&Path>, count: u8) -> Result<()> {
    let Some(path) = out else { return Ok(()) };
    ensure!(!path.as_os_str().is_empty(), "empty output path");
    for part in path.components() {
        if let std::path::Component::Normal(name) = part {
            #[cfg(unix)]
            let len = name.as_encoded_bytes().len();
            #[cfg(windows)]
            let len = {
                use std::os::windows::ffi::OsStrExt;
                name.encode_wide().count()
            };
            ensure!(len <= 255, "output path component too long");
        }
    }
    if !directory_target(path) {
        ensure!(count == 1, "multiple results require an output directory");
        match path.symlink_metadata() {
            Ok(_) => bail!("output already exists"),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).context("cannot inspect output path"),
        }
    }
    output_parent(path)?;
    Ok(())
}

fn prepare_output(path: &Path) -> Result<()> {
    let parent = output_parent(path)?;
    fs::create_dir_all(&parent)?;
    ensure!(output_parent(path)? == parent, "output directory changed");
    Ok(())
}

pub fn preflight_output(path: &Path) -> Result<()> {
    prepare_output(path)?;
    let parent = output_parent(path)?;
    let tmp = parent.join(format!(".{}.part", Uuid::new_v4()));
    let dest = tmp.with_extension("probe");
    crate::platform::file()
        .create_new(true)
        .write(true)
        .open(&tmp)
        .context("cannot write to output directory")?;
    let linked = fs::hard_link(&tmp, &dest);
    let cleanup = fs::remove_file(&tmp);
    linked.context("cannot publish files in output directory")?;
    fs::remove_file(dest)?;
    cleanup?;
    Ok(())
}

pub fn image_targets(path: &Path) -> Vec<PathBuf> {
    let mut targets = vec![path.to_owned()];
    for ext in ["jpg", "png", "webp"] {
        if !path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
            s.eq_ignore_ascii_case(ext) || (ext == "jpg" && s.eq_ignore_ascii_case("jpeg"))
        }) {
            targets.push(path.with_extension(ext));
        }
    }
    targets
}

pub(super) fn check_copy(out: Option<&Path>, count: u8, video: bool) -> Result<()> {
    check_out(out, count)?;
    if let Some(file) = out.filter(|p| !directory_target(p)) {
        let formats: &[&str] = if video {
            &["mp4"]
        } else {
            &["jpg", "jpeg", "png", "webp"]
        };
        let suffix = file
            .extension()
            .and_then(|v| v.to_str())
            .context("missing output extension")?;
        ensure!(
            formats.iter().any(|ext| ext.eq_ignore_ascii_case(suffix)),
            "invalid output extension"
        );
    }
    Ok(())
}

pub fn check_destination(out: Option<&Path>, count: u8, video: bool) -> Result<()> {
    check_copy(out, count, video)?;
    if !video && let Some(file) = out.filter(|p| !directory_target(p)) {
        for alternate in image_targets(file).into_iter().skip(1) {
            match alternate.symlink_metadata() {
                Ok(_) => bail!("possible output already exists, choose another name"),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e).context("cannot check alternate output name"),
            }
        }
    }
    Ok(())
}

pub(super) fn verify_copy(source: &Path, dest: &Path) -> Result<()> {
    let meta = dest.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.len() == source.metadata()?.len(),
        "output already exists"
    );
    let mut a = fs::File::open(dest)?;
    let mut b = fs::File::open(source)?;
    let mut buf = vec![0; 128 * 1024];
    let mut copy = vec![0; 128 * 1024];
    loop {
        let n = a.read(&mut buf)?;
        if n == 0 {
            break;
        }
        b.read_exact(&mut copy[..n])?;
        ensure!(buf[..n] == copy[..n], "output already exists");
    }
    ensure!(b.read(&mut copy)? == 0, "output already exists");
    Ok(())
}

pub fn publish(source: &Path, out: &Path, media_id: Uuid, ext: &str) -> Result<PathBuf> {
    prepare_output(out)?;
    let mut dest = if out.is_dir() {
        out.join(format!("{media_id}.{ext}"))
    } else {
        out.to_owned()
    };
    let suffix = dest
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if suffix != ext && !(ext == "jpg" && suffix == "jpeg") {
        ensure!(
            matches!(suffix.as_str(), "png" | "jpg" | "jpeg" | "webp")
                && matches!(ext, "png" | "jpg" | "webp"),
            "output format mismatch"
        );
        dest.set_extension(ext);
    }
    if dest.symlink_metadata().is_ok() {
        verify_copy(source, &dest)?;
        return Ok(dest);
    }
    let temp = dest.with_file_name(format!(".{}.part", Uuid::new_v4()));
    let cloned = platform::clone_copy(source, &temp);
    let mut file = platform::file()
        .create_new(!cloned)
        .write(true)
        .open(&temp)?;
    let saved = (|| -> Result<()> {
        if !cloned {
            io::copy(&mut fs::File::open(source)?, &mut file)?;
        }
        file.sync_all()?;
        fs::hard_link(&temp, &dest).context("cannot publish output, choose a new destination")?;
        Ok(())
    })();
    let _ = fs::remove_file(temp);
    saved?;
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    platform::sync_dir(parent)?;
    Ok(dest)
}

pub fn deliver(verified: Vec<(Value, Asset)>, out: Option<&Path>) -> Result<Vec<Value>> {
    let mut files = Vec::new();
    let mut missing = Vec::new();
    let mut first_error = None;
    for (file, asset) in verified {
        match receipt(file, asset, out) {
            Ok(saved) => files.push(saved),
            Err(error) => {
                first_error.get_or_insert(error);
                missing.push(asset.media_id);
            }
        }
    }
    if let Some(error) = first_error {
        if files.is_empty() && missing.len() == 1 {
            return Err(error);
        }
        return Err(diagnostics::JobReport(json!({"state":"delivery_failed","detail":"partial publication, recover to a fresh destination","files":files,"delivered":files.len(),"missing_ids":missing,"next":"recover","retry":false})).into());
    }
    Ok(files)
}

fn receipt(mut file: Value, asset: Asset, out: Option<&Path>) -> Result<Value> {
    file["media_id"] = json!(asset.media_id);
    if let Some(id) = asset.workflow_id {
        file["workflow_id"] = json!(id)
    }
    if let Some(out) = out {
        let path = Path::new(file["path"].as_str().context("missing download")?);
        let dest = publish(
            path,
            out,
            asset.media_id,
            file["ext"].as_str().context("missing output format")?,
        )?;
        file["path"] = json!(dest);
    }
    Ok(file)
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Delivery {
    Complete,
    Partial,
}

pub fn delivery(saved: usize, count: u8) -> Delivery {
    if saved == usize::from(count) {
        Delivery::Complete
    } else {
        Delivery::Partial
    }
}
