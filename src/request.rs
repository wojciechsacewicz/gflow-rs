use super::*;

pub fn configured_budget() -> Result<Option<u32>> {
    std::env::var_os("GFLOW_RS_VIDEO_BUDGET")
        .map(|s| {
            s.to_string_lossy()
                .parse()
                .context("credit_guard: invalid GFLOW_RS_VIDEO_BUDGET")
        })
        .transpose()
}

fn video_limit(input: &mut Value) -> Result<()> {
    let ceiling = configured_budget()?;
    let limit = match input.get("max_credits") {
        Some(v) => {
            serde_json::from_value(v.clone()).context("credit_guard: invalid max_credits")?
        }
        None => ceiling.unwrap_or(0),
    };
    ensure!(
        ceiling.is_none_or(|cap| limit <= cap),
        "credit_guard: max_credits exceeds GFLOW_RS_VIDEO_BUDGET"
    );
    input["max_credits"] = json!(limit);
    Ok(())
}

pub fn model(name: &str) -> &str {
    match name.trim().to_ascii_lowercase().as_str() {
        "nano3" | "nano-3" | "nano banana 3" => IMAGE_MODEL,
        "omni" | "omni-flash" | "omni 1.2 flash" => VIDEO_MODEL,
        _ => name,
    }
}

pub fn ensure_id(input: &mut Value) -> Result<Uuid> {
    let obj = input.as_object_mut().context("expected a JSON object")?;
    let id: Uuid = serde_json::from_value(
        obj.entry("id")
            .or_insert_with(|| json!(Uuid::new_v4()))
            .clone(),
    )
    .context("invalid job id")?;
    ensure!(!id.is_nil(), "invalid job id");
    Ok(id)
}

pub fn generation(kind: &str, input: &mut Value) -> Result<()> {
    ensure!(input.is_object(), "expected a job object");
    if input.get("project").is_none()
        && let Some(pin) = std::env::var_os("GFLOW_RS_PROJECT")
    {
        input["project"] = json!(pin.to_str().context("invalid GFLOW_RS_PROJECT")?);
    }
    if kind == "video" {
        video_limit(input)?;
    }
    Ok(())
}

pub fn prepare(args: &[&str], input: &mut Value) -> Result<()> {
    match args {
        ["check" | "plan", kind] | [kind] if MODES.contains(kind) => generation(kind, input)?,
        ["clip", _, _] | ["upscale", _]
            if args[0] == "clip"
                || (input["mode"] == "video"
                    && input["resolution"]
                        .as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case("4k"))) =>
        {
            ensure!(input.is_object(), "expected a job object");
            video_limit(input)?;
        }
        ["recover" | "download"] if input.get("project").is_none() => {
            input["project"] = json!(catalog::infer_project(args[0], input)?);
        }
        _ => {}
    }
    if matches!(
        args,
        ["image" | "video" | "upload"]
            | ["project", "create"]
            | ["clip", _, "run"]
            | ["upscale", "run"]
    ) {
        ensure_id(input)?;
    }
    Ok(())
}
