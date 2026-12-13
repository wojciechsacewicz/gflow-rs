use super::*;

fn check_out(out: Option<&Path>, count: u8) -> Result<()> {
    let Some(path) = out else { return Ok(()) };
    ensure!(!path.as_os_str().is_empty(), "empty output path");
    let parent = if path.is_dir() {
        path
    } else {
        ensure!(
            count == 1,
            "multiple results require an existing output directory"
        );
        ensure!(
            path.symlink_metadata()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound),
            "output already exists"
        );
        let parent = path.parent().context("invalid output path")?;
        if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        }
    };
    ensure!(parent.is_dir(), "output directory does not exist");
    ensure!(
        !parent.canonicalize()?.starts_with(home()?.canonicalize()?),
        "choose an output outside private storage"
    );
    Ok(())
}

pub fn check_destination(out: Option<&Path>, count: u8, video: bool) -> Result<()> {
    check_out(out, count)?;
    if let Some(file) = out.filter(|p| !p.is_dir()) {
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
    let mut file = fs::File::options()
        .create_new(true)
        .write(true)
        .mode(0o600)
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
