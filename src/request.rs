use super::*;

pub fn parse_json(bytes: &[u8]) -> serde_json::Result<Value> {
    use serde::de::{Deserializer, Error, MapAccess, SeqAccess, Visitor};
    struct Unique(Value);
    impl<'de> Deserialize<'de> for Unique {
        fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
            d.deserialize_any(Json).map(Unique)
        }
    }
    struct Json;
    impl<'de> Visitor<'de> for Json {
        type Value = Value;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("JSON with unique keys")
        }
        fn visit_unit<E>(self) -> std::result::Result<Value, E> {
            Ok(Value::Null)
        }
        fn visit_bool<E>(self, v: bool) -> std::result::Result<Value, E> {
            Ok(v.into())
        }
        fn visit_i64<E>(self, v: i64) -> std::result::Result<Value, E> {
            Ok(v.into())
        }
        fn visit_u64<E>(self, v: u64) -> std::result::Result<Value, E> {
            Ok(v.into())
        }
        fn visit_f64<E>(self, v: f64) -> std::result::Result<Value, E> {
            Ok(v.into())
        }
        fn visit_str<E>(self, v: &str) -> std::result::Result<Value, E> {
            Ok(v.into())
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Value, A::Error> {
            let mut rows = Vec::new();
            while let Some(Unique(v)) = seq.next_element()? {
                rows.push(v);
            }
            Ok(Value::Array(rows))
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Value, A::Error> {
            let mut obj = serde_json::Map::new();
            while let Some(key) = map.next_key::<String>()? {
                if obj.contains_key(&key) {
                    return Err(A::Error::custom("duplicate JSON field"));
                }
                obj.insert(key, map.next_value::<Unique>()?.0);
            }
            Ok(Value::Object(obj))
        }
    }
    serde_json::from_slice::<Unique>(bytes).map(|v| v.0)
}

pub fn configured_budget() -> Result<Option<u32>> {
    std::env::var_os("GFLOW_RS_VIDEO_BUDGET")
        .map(|s| {
            s.to_string_lossy()
                .parse()
                .context("credit_guard: invalid GFLOW_RS_VIDEO_BUDGET")
        })
        .transpose()
}

pub fn credits(value: &Value, field: &str) -> Result<u32> {
    value
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .with_context(|| format!("credit_guard: invalid {field}"))
}

fn video_limit(input: &mut Value) -> Result<()> {
    let ceiling = configured_budget()?;
    let limit = match input.get("max_credits") {
        Some(v) => credits(v, "max_credits")?,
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

pub fn require_tools(video: bool) -> Result<()> {
    let absent = missing(video);
    ensure!(
        absent.is_empty(),
        "missing required tools before submission: {}",
        absent.join(", ")
    );
    Ok(())
}

pub fn missing(video: bool) -> Vec<&'static str> {
    ["curl", "ffprobe"]
        .into_iter()
        .filter(|name| (video || *name == "curl") && !platform::available(name))
        .collect()
}

fn destination(input: &mut Value) -> Result<()> {
    let obj = input.as_object_mut().context("expected object")?;
    for key in ["out_file", "out_dir"] {
        if let Some(raw) = obj.remove(key) {
            ensure!(
                !obj.contains_key("out"),
                "choose one of out, out_file or out_dir"
            );
            let path = raw
                .as_str()
                .filter(|v| !v.is_empty())
                .context("invalid output path")?;
            let dest = std::path::Path::new(path);
            let name = if key == "out_dir" {
                ensure!(
                    !dest.try_exists()? || dest.is_dir(),
                    "out_dir must be a directory"
                );
                format!("{path}/")
            } else {
                ensure!(
                    !dest.is_dir() && dest.extension().is_some() && !path.ends_with(['/', '\\']),
                    "out_file requires a filename with extension"
                );
                path.to_owned()
            };
            obj.insert("out".into(), json!(name));
        }
    }
    Ok(())
}

pub fn generation(kind: &str, input: &mut Value) -> Result<()> {
    destination(input)?;
    if input.get("project").is_none()
        && let Some(pin) = std::env::var_os("GFLOW_RS_PROJECT")
    {
        input["project"] = json!(pin.to_str().context("invalid GFLOW_RS_PROJECT")?);
    }
    if kind == "video" {
        video_limit(input)?;
    } else if let Some(value) = input.get("max_credits") {
        credits(value, "max_credits")?;
    }
    Ok(())
}

pub fn prepare(args: &[&str], input: &mut Value) -> Result<()> {
    if matches!(args, ["download" | "recover"] | ["upscale", _]) {
        destination(input)?;
    }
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
