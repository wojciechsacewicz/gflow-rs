use super::*;

pub fn directory_target(path: &Path) -> bool {
    path.is_dir() || (!path.exists() && path.extension().is_none())
}

pub fn output_parent(path: &Path) -> Result<PathBuf> {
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
    if !directory_target(path) {
        ensure!(count == 1, "multiple results require an output directory");
        ensure!(
            path.symlink_metadata()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound),
            "output already exists"
        );
    }
    output_parent(path)?;
    Ok(())
}

pub fn prepare_output(path: &Path) -> Result<()> {
    let parent = output_parent(path)?;
    fs::create_dir_all(&parent)?;
    ensure!(output_parent(path)? == parent, "output directory changed");
    Ok(())
}

pub fn check_destination(out: Option<&Path>, count: u8, video: bool) -> Result<()> {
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

pub fn publish(source: &Path, out: &Path, media_id: Uuid, ext: &str) -> Result<PathBuf> {
    check_out(Some(out), 1)?;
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
        ensure!(
            dest.symlink_metadata()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound),
            "output already exists, choose another name"
        );
    }
    let temp = dest.with_file_name(format!(".{}.part", Uuid::new_v4()));
    let mut file = crate::platform::file()
        .create_new(true)
        .write(true)
        .open(&temp)?;
    let saved = (|| -> Result<()> {
        io::copy(&mut fs::File::open(source)?, &mut file)?;
        file.sync_all()?;
        fs::hard_link(&temp, &dest).context("cannot publish output, choose a new destination")?;
        Ok(())
    })();
    let _ = fs::remove_file(temp);
    saved?;
    Ok(dest)
}

pub fn deliver(verified: Vec<(Value, Asset)>, out: Option<&Path>) -> Result<Vec<Value>> {
    verified
        .into_iter()
        .map(|(f, a)| receipt(f, a, out))
        .collect()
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
